use std::{
   cell::{
      Cell,
      RefCell,
   },
   ffi::c_void,
   panic::{
      self,
      AssertUnwindSafe,
   },
   ptr,
   sync::{
      Mutex,
      OnceLock,
      PoisonError,
      atomic::{
         AtomicBool,
         Ordering,
      },
   },
   time::{
      Duration,
      Instant,
   },
};

use phoenix_hook::image::Image;
use phoenix_runtime::{
   FolderIcon,
   FolderRules,
   lists::{
      self,
      SideList,
   },
};
use phoenix_sigs::locate::rail_folders::{
   RailFolders,
   SET_ITEMS,
};

use crate::{
   gpui::{
      self,
      RawAnyElement,
      RawDiv,
      RcFnVtbl,
      W_FULL,
      gpui_px,
      noop_drop,
      push_any,
      push_div,
      raw_div,
      style_div,
      v_stack,
      write_any,
   },
   modal::{
      self,
      MouseButton,
   },
   server_list,
};

type ScopeFn = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type SetFn = unsafe extern "C" fn(*mut c_void, u64, bool);
type ReloadFn = unsafe extern "C" fn(*mut u8, *mut c_void);
type OpenFn = unsafe extern "C" fn(*const u8, *const u64) -> bool;
type RowsFn = unsafe extern "C" fn(*mut *mut u8, *mut u8, *mut c_void, *mut c_void) -> usize;
type ShownFn = unsafe extern "C" fn(*mut c_void, *mut c_void, *const u64) -> f32;

const MOST_POSITIONS: usize = 2000;
const MOST_SERVERS: usize = 1000;
const MOST_ASKED: usize = 64;
const SINGLE: usize = usize::MAX;
const ALIGN_CENTER: u8 = 4;
const ALIGN_START: u8 = 2;
const HEAD_PX: f32 = 56.0;
const DISPLAY_FLEX: u8 = 1;
const COLUMN: u8 = 1;
const OVERFLOW_VISIBLE: u8 = 0;
const OVERFLOW_HIDDEN: u8 = 2;
const TILE_GAP: f32 = 8.0;
const SLIDE_TIME: Duration = Duration::from_millis(200);
const SETTLE_TIME: Duration = Duration::from_millis(500);

static PLACES: OnceLock<RailFolders> = OnceLock::new();
static SHOWN: OnceLock<ShownFn> = OnceLock::new();
static ROWS: OnceLock<(RowsFn, isize)> = OnceLock::new();
static RULES: Mutex<Option<FolderRules>> = Mutex::new(None);
static FRESH: AtomicBool = AtomicBool::new(false);
static FAILED: AtomicBool = AtomicBool::new(false);
static UNSETTLED: AtomicBool = AtomicBool::new(false);

thread_local! {
   static SEEN: RefCell<Option<Seen>> = const { RefCell::new(None) };
   static HOME_PRESSED: Cell<bool> = const { Cell::new(false) };
   static ASKED: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
   static FITS: Cell<bool> = const { Cell::new(false) };
   static OPEN: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
   static CHANGED: Cell<Option<Instant>> = const { Cell::new(None) };
   static SLIDE: Cell<Slide> = const { Cell::new(Slide::CLOSED) };
   static ROOM: Cell<f32> = const { Cell::new(0.0) };
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Folder {
   id:      u64,
   servers: Vec<u64>,
   open:    bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Seen {
   rail:   usize,
   server: Option<u64>,
   open:   Vec<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Slide {
   from:    f32,
   to:      f32,
   started: Option<Instant>,
}

impl Slide {
   const CLOSED: Self = Self {
      from:    0.0,
      to:      0.0,
      started: None,
   };

   fn passed(self, now: Instant) -> f32 {
      self.started.map_or(1.0, |started| {
         (now.saturating_duration_since(started).as_secs_f32() / SLIDE_TIME.as_secs_f32()).min(1.0)
      })
   }

   fn share(self, now: Instant) -> f32 {
      let left = 1.0 - self.passed(now);
      (self.to - self.from).mul_add(1.0 - left.powi(3), self.from)
   }

   fn toward(self, open: bool, now: Instant, animate: bool) -> Self {
      let to = if open { 1.0 } else { 0.0 };
      if !animate {
         return Self {
            from: to,
            to,
            started: None,
         };
      }
      if self.to == to {
         return self;
      }
      Self {
         from: self.share(now),
         to,
         started: Some(now),
      }
   }
}

struct PutBack {
   at:   *mut usize,
   held: usize,
}

impl PutBack {
   unsafe fn emptied(at: *mut usize) -> Self {
      let held = unsafe { at.read_unaligned() };
      unsafe { at.write_unaligned(0) };
      Self { at, held }
   }
}

impl Drop for PutBack {
   fn drop(&mut self) {
      unsafe { self.at.write_unaligned(self.held) };
   }
}

struct Row {
   index: usize,
   node:  *mut u8,
}

pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   match crate::located::RAIL_FOLDERS.get(ix) {
      Ok(found) => {
         let detour = shown_detour as *const () as usize;
         if let Some(usual) = unsafe { crate::hook::<ShownFn>(image, found.shown, detour, "folder servers") } {
            let _ = SHOWN.set(usual);
            let _ = PLACES.set(found);
         }
      },
      Err(err) => log::warn!("folders: {err}, folder rules and the second server bar stay off"),
   }
   match crate::located::RAIL_ROWS.get(ix) {
      Ok(found) => {
         let detour = rows_detour as *const () as usize;
         if let Some(usual) = unsafe { crate::hook::<RowsFn>(image, found.draw, detour, "server list rows") } {
            let _ = ROWS.set((usual, found.index));
         }
      },
      Err(err) => log::warn!("folders: {err}, a hidden server can leave an empty space"),
   }
}

fn rules() -> Option<FolderRules> {
   *RULES.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn set(rules: Option<FolderRules>) -> bool {
   if PLACES.get().is_none() || server_list::ENTRIES.get().is_none() {
      return false;
   }
   let before = std::mem::replace(&mut *RULES.lock().unwrap_or_else(PoisonError::into_inner), rules);
   if before == rules {
      return true;
   }
   if before.is_none() {
      FRESH.store(true, Ordering::Release);
   }
   FAILED.store(false, Ordering::Release);
   UNSETTLED.store(true, Ordering::Release);
   server_list::refilter();
   crate::accessories::invalidate_discord_windows();
   true
}

pub fn channel_drawn(channel: u64) {
   let follows_server = || {
      rules().is_some_and(|rules| rules.close_on_other_server || rules.close_after_pick || rules.open_with_server)
   };
   if ASKED.with_borrow(|asked| asked.contains(&channel)) || !follows_server() {
      return;
   }
   ASKED.with_borrow_mut(|asked| {
      if asked.len() == MOST_ASKED {
         asked.clear();
      }
      asked.push(channel);
   });
   server_list::invalidate();
}

unsafe fn read<T: Copy>(base: *const u8, offset: isize) -> T {
   unsafe { base.offset(offset).cast::<T>().read_unaligned() }
}

unsafe fn list(base: *const u8, start: isize, len: isize, most: usize) -> Option<(*const u8, usize)> {
   let (start, len) = unsafe { (read::<*const u8>(base, start), read::<usize>(base, len)) };
   (!start.is_null() && start.addr().is_multiple_of(align_of::<usize>()) && len <= most).then_some((start, len))
}

unsafe fn folder_at(at: &RailFolders, guild_id: isize, rail: *const u8, node: *const u8) -> Option<Folder> {
   unsafe {
      if read::<usize>(node, 0) == SINGLE {
         return None;
      }
      let (guilds, count) = list(node, at.guilds, at.guilds_len, MOST_SERVERS)?;
      let guilds = guilds.cast::<*const u8>();
      let servers = (0..count)
         .map(|index| guilds.add(index).read())
         .filter(|guild| !guild.is_null() && guild.addr().is_multiple_of(align_of::<usize>()))
         .map(|guild| read::<u64>(guild, guild_id))
         .collect();
      let id = read::<u64>(node, at.folder_id);
      let is_open = std::mem::transmute::<usize, OpenFn>(at.open);
      Some(Folder {
         id,
         servers,
         open: is_open(rail.offset(at.expanded), &raw const id),
      })
   }
}

unsafe fn folders(at: &RailFolders, rail: *const u8) -> Option<Vec<Folder>> {
   let guild_id = server_list::ENTRIES.get()?.guild_id;
   let (nodes, count) = unsafe { list(rail, at.positions, at.positions_len, MOST_POSITIONS) }?;
   if count == 0 {
      return None;
   }
   Some(
      (0..count)
         .filter_map(|index| unsafe { folder_at(at, guild_id, rail, nodes.add(index * at.stride)) })
         .collect(),
   )
}

unsafe fn selected(at: &RailFolders, rail: *const u8) -> Option<u64> {
   unsafe { (read::<u64>(rail, at.selected) == 1).then(|| read(rail, at.selected + 8)) }
}

fn decide(
   rules: &FolderRules,
   folders: &[Folder],
   before: &Seen,
   server: Option<u64>,
   home: bool,
) -> Vec<(u64, bool)> {
   let mut open = folders
      .iter()
      .filter(|folder| folder.open)
      .map(|folder| folder.id)
      .collect::<Vec<_>>();
   let mut opened = match open.iter().filter(|id| !before.open.contains(id)).collect::<Vec<_>>().as_slice() {
      &[&id] => Some(id),
      _ => None,
   };
   if before.server != server {
      let holder = folders
         .iter()
         .find(|folder| server.is_some_and(|server| folder.servers.contains(&server)));
      match holder {
         Some(folder) if folder.open => {
            if rules.close_after_pick {
               open.retain(|&id| id != folder.id);
            }
         },
         Some(folder) => {
            if rules.open_with_server {
               open.push(folder.id);
               opened = Some(folder.id);
            }
         },
         None => {
            if rules.close_on_other_server {
               open.clear();
            }
         },
      }
   }
   if home && rules.close_on_home {
      open.clear();
   }
   if rules.one_at_a_time
      && let Some(opened) = opened
      && open.contains(&opened)
   {
      open.retain(|&id| id == opened);
   }
   folders
      .iter()
      .filter_map(|folder| {
         let wanted = open.contains(&folder.id);
         (wanted != folder.open).then_some((folder.id, wanted))
      })
      .collect()
}

fn next(rules: &FolderRules, folders: &[Folder], rail: usize, server: Option<u64>, home: bool) -> Vec<(u64, bool)> {
   let before = SEEN.take().filter(|before| before.rail == rail);
   if before.as_ref().is_none_or(|before| before.server != server) {
      ASKED.with_borrow_mut(Vec::clear);
   }
   let moves = before.map_or_else(Vec::new, |before| decide(rules, folders, &before, server, home));
   let open = folders
      .iter()
      .filter(|folder| {
         moves
            .iter()
            .find(|(id, _)| *id == folder.id)
            .map_or(folder.open, |&(_, open)| open)
      })
      .map(|folder| folder.id)
      .collect();
   SEEN.set(Some(Seen { rail, server, open }));
   moves
}

unsafe fn apply(at: &RailFolders, rail: *mut u8, cx: *mut c_void, moves: &[(u64, bool)]) {
   unsafe {
      let scope = std::mem::transmute::<usize, ScopeFn>(at.scope)(cx);
      let client = std::mem::transmute::<usize, ScopeFn>(at.client)(scope);
      let set = std::mem::transmute::<usize, SetFn>(at.set);
      for &(id, open) in moves {
         set(client, id, open);
      }
      std::mem::transmute::<usize, ReloadFn>(at.reload)(rail, cx);
   }
}

pub unsafe fn follow(rail: *mut u8, cx: *mut c_void) {
   let home = HOME_PRESSED.take();
   if FRESH.swap(false, Ordering::AcqRel) {
      SEEN.set(None);
   }
   let (Some(at), Some(rules)) = (PLACES.get(), rules()) else {
      OPEN.with_borrow_mut(Vec::clear);
      return;
   };
   if rail.is_null() || cx.is_null() {
      return;
   }
   let moves = panic::catch_unwind(AssertUnwindSafe(|| unsafe {
      let folders = folders(at, rail)?;
      Some(next(&rules, &folders, rail.addr(), selected(at, rail), home))
   }));
   match moves {
      Ok(Some(moves)) if !moves.is_empty() => unsafe { apply(at, rail, cx, &moves) },
      Ok(_) => {},
      Err(_) => log::warn!("folders: reading the server folders failed, nothing was opened or closed"),
   }
   if !rules.second_bar {
      OPEN.with_borrow_mut(Vec::clear);
      return;
   }
   let open = panic::catch_unwind(AssertUnwindSafe(|| {
      let rows = unsafe { open_rows(at, rail) };
      rows.iter().map(|row| row.index).collect::<Vec<_>>()
   }));
   settle(open.unwrap_or_default(), Instant::now());
}

fn settle(open: Vec<usize>, now: Instant) {
   let changed = OPEN.with_borrow(|before| *before != open) | UNSETTLED.swap(false, Ordering::AcqRel);
   if changed {
      OPEN.set(open);
      CHANGED.set(Some(now));
      crate::arrange::redraw_row();
   }
   if CHANGED.get().is_some_and(|at| now.saturating_duration_since(at) < SETTLE_TIME) {
      server_list::remeasure();
      crate::accessories::invalidate_discord_windows();
   }
}

fn in_charge() -> Option<FolderRules> {
   rules().filter(|rules| rules.second_bar && FITS.get() && !FAILED.load(Ordering::Acquire))
}

pub fn room() -> f32 {
   ROOM.get()
}

pub fn make_room(bar: Option<f32>) -> f32 {
   let fits = bar.is_some();
   if FITS.replace(fits) != fits && rules().is_some_and(|rules| rules.second_bar) {
      server_list::refilter();
      crate::accessories::invalidate_discord_windows();
   }
   let now = Instant::now();
   let rules = in_charge();
   let slide = match rules {
      Some(rules) => SLIDE.get().toward(OPEN.with_borrow(|open| !open.is_empty()), now, rules.animate),
      None => Slide::CLOSED,
   };
   SLIDE.set(slide);
   let room = (bar.unwrap_or(0.0) * slide.share(now)).round();
   let before = ROOM.replace(room);
   if slide.passed(now) < 1.0 || before != room {
      server_list::invalidate();
      crate::arrange::redraw_row();
   }
   room
}

pub fn panel_place(left: f32, wide: f32, room: f32) -> [f32; 2] {
   [left - room, wide + room]
}

unsafe fn row_node(at: &RailFolders, rail: *const u8, index: usize) -> Option<*mut u8> {
   let entries = server_list::ENTRIES.get()?;
   unsafe {
      let (rows, count) = list(rail, entries.entries, entries.len, MOST_POSITIONS)?;
      if index >= count {
         return None;
      }
      let row = rows.add(index * entries.stride);
      if row.cast::<u32>().read_unaligned() != at.position_tag {
         return None;
      }
      let slot = read::<usize>(row, entries.payload);
      let (nodes, known) = list(rail, at.positions, at.positions_len, MOST_POSITIONS)?;
      (slot < known).then(|| nodes.add(slot * at.stride).cast_mut())
   }
}

fn sound(guild: *const u8) -> bool {
   !guild.is_null() && guild.addr().is_multiple_of(align_of::<usize>())
}

unsafe fn is_hidden(guild: *const u8, guild_id: isize) -> bool {
   sound(guild) && lists::hidden(SideList::Servers, unsafe { read(guild, guild_id) })
}

unsafe fn guilds_of(at: &RailFolders, node: *const u8) -> Option<Vec<*const u8>> {
   unsafe {
      if read::<usize>(node, 0) == SINGLE {
         return None;
      }
      let (guilds, count) = list(node, at.guilds, at.guilds_len, MOST_SERVERS)?;
      let guilds = guilds.cast::<*const u8>();
      Some((0..count).map(|child| guilds.add(child).read()).collect())
   }
}

pub unsafe fn hides_row(rail: *const u8, index: usize) -> bool {
   let (Some(at), Some(entries)) = (PLACES.get(), server_list::ENTRIES.get()) else {
      return false;
   };
   unsafe {
      let Some(node) = row_node(at, rail, index) else {
         return false;
      };
      if read::<usize>(node, 0) == SINGLE {
         return is_hidden(read(node, at.guilds), entries.guild_id);
      }
      guilds_of(at, node)
         .is_some_and(|guilds| !guilds.is_empty() && guilds.iter().all(|&guild| is_hidden(guild, entries.guild_id)))
   }
}

struct Thinned {
   node:   *mut u8,
   at:     &'static RailFolders,
   guilds: *const u8,
   count:  usize,
   _kept:  Vec<*const u8>,
}

impl Drop for Thinned {
   fn drop(&mut self) {
      unsafe {
         self.node.offset(self.at.guilds).cast::<*const u8>().write_unaligned(self.guilds);
         self.node.offset(self.at.guilds_len).cast::<usize>().write_unaligned(self.count);
      }
   }
}

unsafe fn thin(rail: *mut u8, index: usize) -> Option<Thinned> {
   if rail.is_null() || !lists::hides(SideList::Servers) {
      return None;
   }
   let at = PLACES.get()?;
   let guild_id = server_list::ENTRIES.get()?.guild_id;
   unsafe {
      let node = row_node(at, rail, index)?;
      let mut kept = guilds_of(at, node)?;
      let count = kept.len();
      kept.retain(|&guild| !is_hidden(guild, guild_id));
      if kept.is_empty() || kept.len() == count {
         return None;
      }
      let held = Thinned {
         node,
         at,
         guilds: read(node, at.guilds),
         count,
         _kept: kept,
      };
      node.offset(at.guilds).cast::<*const u8>().write_unaligned(held._kept.as_ptr().cast());
      node.offset(at.guilds_len).cast::<usize>().write_unaligned(held._kept.len());
      Some(held)
   }
}

pub fn without_hidden<T>(rail: *mut u8, index: usize, draw: impl FnOnce() -> T) -> T {
   let thinned = panic::catch_unwind(AssertUnwindSafe(|| unsafe { thin(rail, index) }));
   let _put_back = thinned.ok().flatten();
   draw()
}

unsafe extern "C" fn rows_detour(asked: *mut *mut u8, rail: *mut u8, window: *mut c_void, cx: *mut c_void) -> usize {
   let (usual, index) = *ROWS.wait();
   let _ = panic::catch_unwind(AssertUnwindSafe(|| unsafe { skip_hidden(asked, rail, index) }));
   unsafe { usual(asked, rail, window, cx) }
}

unsafe fn skip_hidden(asked: *mut *mut u8, rail: *mut u8, at: isize) {
   if asked.is_null() || rail.is_null() || crate::arrange::own_bar() || !lists::hides(SideList::Servers) {
      return;
   }
   unsafe {
      let taken = asked.read();
      if taken.is_null() || read::<usize>(taken, 0) == 0 {
         return;
      }
      let index = read::<usize>(taken, at);
      if server_list::hides_row(rail, index) {
         taken.offset(at).cast::<usize>().write_unaligned(usize::MAX);
      }
   }
}

unsafe fn open_row(at: &RailFolders, rail: *const u8, index: usize) -> Option<Row> {
   unsafe {
      let node = row_node(at, rail, index)?;
      if read::<usize>(node, 0) == SINGLE {
         return None;
      }
      let id = read::<u64>(node, at.folder_id);
      let is_open = std::mem::transmute::<usize, OpenFn>(at.open);
      if !is_open(rail.offset(at.expanded), &raw const id) {
         return None;
      }
      let guilds = guilds_of(at, node)?;
      let drawn = !guilds.is_empty() && guilds.iter().all(|&guild| sound(guild)) && !hides_row(rail, index);
      drawn.then_some(Row { index, node })
   }
}

unsafe fn open_rows(at: &RailFolders, rail: *const u8) -> Vec<Row> {
   let count = server_list::ENTRIES
      .get()
      .and_then(|entries| unsafe { list(rail, entries.entries, entries.len, MOST_POSITIONS) })
      .map_or(0, |(_, count)| count);
   (0..count)
      .filter_map(|index| unsafe { open_row(at, rail, index) })
      .collect()
}

pub fn draw_row<T>(rail: *mut u8, index: usize, draw: impl FnOnce() -> T) -> T {
   without_hidden(rail, index, || {
      let emptied = panic::catch_unwind(AssertUnwindSafe(|| unsafe { without_servers(rail, index) }));
      let _put_back = emptied.ok().flatten();
      draw()
   })
}

unsafe fn without_servers(rail: *mut u8, index: usize) -> Option<PutBack> {
   let rules = in_charge()?;
   let at = PLACES.get()?;
   if rail.is_null() {
      return None;
   }
   unsafe {
      let row = open_row(at, rail, index)?;
      let field = if rules.keep_icons {
         rail.offset(at.expanded + SET_ITEMS)
      } else {
         row.node.offset(at.guilds_len)
      };
      Some(PutBack::emptied(field.cast::<usize>()))
   }
}

pub unsafe fn add_bar(out: *mut u8, rail: *mut u8, window: *mut c_void, cx: *mut c_void) {
   let room = ROOM.get();
   let (Some(at), Some(rules)) = (PLACES.get(), in_charge()) else {
      return;
   };
   if room <= 0.0 || out.is_null() || rail.is_null() {
      return;
   }
   let built = panic::catch_unwind(AssertUnwindSafe(|| unsafe { second_bar(at, &rules, rail, window, cx, room) }));
   let joined = built.ok().flatten().is_some_and(|bar| unsafe { join(out, bar) });
   if !joined && !FAILED.swap(true, Ordering::AcqRel) {
      log::warn!("folders: the second server bar could not be drawn and stays off");
      server_list::refilter();
      crate::accessories::invalidate_discord_windows();
   }
}

unsafe fn join(out: *mut u8, bar: RawDiv) -> bool {
   let (Some(size), Some(mut row)) = (gpui::layout().map(|layout| layout.div.size), raw_div()) else {
      return false;
   };
   style_div(&mut row, |s| {
      s.set(s.at.display, DISPLAY_FLEX);
      s.lengths(&s.at.size, W_FULL);
   });
   let wide = gpui_px(crate::arrange::rail_wide());
   let mut servers = RawDiv::zeroed();
   unsafe { ptr::copy_nonoverlapping(out, servers.as_mut_ptr(), size) };
   style_div(&mut servers, |s| {
      s.lengths(&[s.at.size[0], s.at.min_size[0], s.at.max_size[0]], wide);
      s.float(s.at.flex_shrink, 0.0);
   });
   let row = push_div(push_div(row, servers), bar);
   unsafe { ptr::copy_nonoverlapping(row.as_ptr(), out, size) };
   true
}

unsafe fn second_bar(
   at: &RailFolders,
   rules: &FolderRules,
   rail: *mut u8,
   window: *mut c_void,
   cx: *mut c_void,
   room: f32,
) -> Option<RawDiv> {
   let bar = crate::arrange::rail_wide();
   let mut shelf = modal::sideways("velacord-folder-servers", bar, 0.0)?;
   style_div(&mut shelf, |s| {
      s.length(s.at.size[1], W_FULL);
      s.float(s.at.flex_shrink, 0.0);
      s.set(s.at.overflow_y, s.read(s.at.overflow_x));
      s.set(s.at.overflow_x, OVERFLOW_VISIBLE);
      s.set(s.at.flex_direction, COLUMN);
      s.set(s.at.align_items, ALIGN_START);
   });
   modal::block_mouse(&mut shelf);
   let rows = unsafe { open_rows(at, rail) };
   let with_icon = shows_icon(rules.icon, rows.len());
   for row in &rows {
      let cell = if with_icon {
         unsafe { whole_folder(rail, row, bar, window, cx) }
      } else {
         unsafe { only_servers(rail, row, bar, window, cx) }
      };
      shelf = push_div(shelf, cell?);
   }
   let mut foot = raw_div()?;
   style_div(&mut foot, |s| {
      s.length(s.at.size[1], gpui_px(TILE_GAP));
      s.float(s.at.flex_shrink, 0.0);
   });
   shelf = push_div(shelf, foot);
   let mut holder = raw_div()?;
   style_div(&mut holder, |s| {
      s.set(s.at.display, DISPLAY_FLEX);
      s.float(s.at.flex_shrink, 0.0);
      s.length(s.at.size[0], gpui_px(room));
      s.length(s.at.size[1], W_FULL);
      s.length(s.at.padding[2], gpui_px(crate::arrange::under_list()));
      s.set(s.at.overflow_x, OVERFLOW_HIDDEN);
      s.set(s.at.overflow_y, OVERFLOW_HIDDEN);
   });
   Some(push_div(holder, shelf))
}

const fn shows_icon(icon: FolderIcon, open: usize) -> bool {
   match icon {
      FolderIcon::Never => false,
      FolderIcon::Always => true,
      FolderIcon::SeveralOpen => open > 1,
   }
}

fn cell(gap: f32, bar: f32) -> Option<RawDiv> {
   let mut cell = v_stack(gap)?;
   style_div(&mut cell, |s| {
      s.float(s.at.flex_shrink, 0.0);
      s.length(s.at.size[0], gpui_px(bar));
   });
   Some(cell)
}

unsafe fn whole_folder(
   rail: *mut u8,
   row: &Row,
   bar: f32,
   window: *mut c_void,
   cx: *mut c_void,
) -> Option<RawDiv> {
   let mut cell = cell(0.0, bar)?;
   let mut built = unsafe { server_list::native_row(rail, row.index, window, cx) }?;
   push_any(&mut cell, &mut built).then_some(cell)
}

unsafe fn only_servers(
   rail: *mut u8,
   row: &Row,
   bar: f32,
   window: *mut c_void,
   cx: *mut c_void,
) -> Option<RawDiv> {
   let mut whole = unsafe { whole_folder(rail, row, bar, window, cx) }?;
   style_div(&mut whole, |s| s.length(s.at.margin[0], gpui_px(-HEAD_PX)));
   let mut cell = cell(0.0, bar)?;
   style_div(&mut cell, |s| {
      s.set(s.at.overflow_x, OVERFLOW_HIDDEN);
      s.set(s.at.overflow_y, OVERFLOW_HIDDEN);
      s.length(s.at.margin[0], gpui_px(TILE_GAP));
   });
   Some(push_div(cell, whole))
}

unsafe extern "C" fn shown_detour(window: *mut c_void, cx: *mut c_void, folder: *const u64) -> f32 {
   let usual = unsafe { SHOWN.wait()(window, cx, folder) };
   if in_charge().is_some() { 1.0 } else { usual }
}

pub fn wrap_home(built: *mut RawAnyElement) {
   if !rules().is_some_and(|rules| rules.close_on_home) {
      return;
   }
   let Some(mut holder) = v_stack(0.0) else {
      return;
   };
   style_div(&mut holder, |s| s.set(s.at.align_items, ALIGN_CENTER));
   listen_home(&mut holder);
   let mut home = unsafe { ptr::read(built) };
   if push_any(&mut holder, &mut home) {
      write_any(holder, built);
   } else {
      unsafe { ptr::write(built, home) };
   }
}

pub fn listen_home(div: &mut RawDiv) {
   if rules().is_some_and(|rules| rules.close_on_home) {
      modal::listen_mouse_down(div, ptr::null_mut(), &HOME_VTBL);
   }
}

static HOME_VTBL: RcFnVtbl = RcFnVtbl {
   drop_in_place: noop_drop as *const c_void,
   size:          0,
   align:         1,
   call_once:     home_pressed as *const c_void,
   call_mut:      home_pressed as *const c_void,
   call:          home_pressed as *const c_void,
   extra:         ptr::null(),
};

fn pressed(event: *mut u8, phase: u8, hitbox: *const c_void, window: *const c_void) -> bool {
   panic::catch_unwind(|| {
      phase == modal::PHASE_CAPTURE
         && modal::hovered(hitbox, window)
         && unsafe { modal::mouse_button(event.cast()) } == Some(MouseButton::Left)
   })
   .unwrap_or(false)
}

unsafe fn home_pressed(
   _data: *const u8,
   event: *mut u8,
   phase: u8,
   hitbox: *const c_void,
   window: *const c_void,
   _app: *mut u8,
) {
   if pressed(event, phase, hitbox, window) {
      HOME_PRESSED.set(true);
      server_list::invalidate();
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   const IN_A: u64 = 11;
   const ALSO_IN_A: u64 = 12;
   const IN_B: u64 = 21;
   const ALONE: u64 = 90;

   fn folders(open: &[u64]) -> Vec<Folder> {
      [(1, vec![IN_A, ALSO_IN_A]), (2, vec![IN_B]), (3, vec![31, 32])]
         .into_iter()
         .map(|(id, servers)| {
            Folder {
               id,
               servers,
               open: open.contains(&id),
            }
         })
         .collect()
   }

   fn seen(server: Option<u64>, open: &[u64]) -> Seen {
      Seen {
         rail: 1,
         server,
         open: open.to_vec(),
      }
   }

   #[test]
   fn without_rules_nothing_moves() {
      let rules = FolderRules::default();
      for server in [None, Some(IN_A), Some(IN_B), Some(ALONE)] {
         assert!(decide(&rules, &folders(&[1, 3]), &seen(Some(ALONE), &[1]), server, true).is_empty());
      }
   }

   #[test]
   fn a_server_outside_every_folder_closes_all() {
      let rules = FolderRules {
         close_on_other_server: true,
         ..FolderRules::default()
      };
      let open = folders(&[1, 3]);
      let before = seen(Some(IN_A), &[1, 3]);
      assert_eq!(decide(&rules, &open, &before, Some(ALONE), false), [(1, false), (3, false)]);
      assert_eq!(decide(&rules, &open, &before, None, false), [(1, false), (3, false)]);
      assert!(decide(&rules, &open, &before, Some(IN_B), false).is_empty());
      assert!(decide(&rules, &open, &before, Some(IN_A), false).is_empty());
   }

   #[test]
   fn picking_a_server_closes_only_its_open_folder() {
      let rules = FolderRules {
         close_after_pick: true,
         ..FolderRules::default()
      };
      let before = seen(Some(ALONE), &[1, 2]);
      assert_eq!(decide(&rules, &folders(&[1, 2]), &before, Some(IN_A), false), [(1, false)]);
      assert!(decide(&rules, &folders(&[2]), &seen(Some(ALONE), &[2]), Some(IN_A), false).is_empty());
   }

   #[test]
   fn a_closed_folder_opens_with_its_server() {
      let rules = FolderRules {
         open_with_server: true,
         ..FolderRules::default()
      };
      assert_eq!(decide(&rules, &folders(&[2]), &seen(None, &[2]), Some(IN_A), false), [(1, true)]);
      assert!(decide(&rules, &folders(&[1]), &seen(None, &[1]), Some(ALSO_IN_A), false).is_empty());
      let both = FolderRules {
         close_after_pick: true,
         ..rules
      };
      assert_eq!(decide(&both, &folders(&[]), &seen(None, &[]), Some(IN_A), false), [(1, true)]);
      assert_eq!(decide(&both, &folders(&[1]), &seen(None, &[1]), Some(IN_A), false), [(1, false)]);
   }

   #[test]
   fn a_folder_you_open_closes_the_others() {
      let rules = FolderRules {
         one_at_a_time: true,
         ..FolderRules::default()
      };
      let same = Some(ALONE);
      assert_eq!(decide(&rules, &folders(&[1, 2, 3]), &seen(same, &[1, 3]), same, false), [
         (1, false),
         (3, false)
      ]);
      assert!(decide(&rules, &folders(&[1, 3]), &seen(same, &[1, 2, 3]), same, false).is_empty());
      assert!(decide(&rules, &folders(&[1, 3]), &seen(same, &[]), same, false).is_empty());
      let with_server = FolderRules {
         open_with_server: true,
         ..rules
      };
      assert_eq!(decide(&with_server, &folders(&[2, 3]), &seen(same, &[2, 3]), Some(IN_A), false), [
         (1, true),
         (2, false),
         (3, false)
      ]);
   }

   #[test]
   fn home_closes_all_even_when_it_is_open() {
      let rules = FolderRules {
         close_on_home: true,
         ..FolderRules::default()
      };
      assert_eq!(decide(&rules, &folders(&[1, 2]), &seen(None, &[1, 2]), None, true), [(1, false), (2, false)]);
      assert!(decide(&rules, &folders(&[1, 2]), &seen(None, &[1, 2]), None, false).is_empty());
   }

   #[test]
   fn the_bar_slides_open_and_closed() {
      let start = Instant::now();
      let after = |ms: u64| start + Duration::from_millis(ms);
      let opening = Slide::CLOSED.toward(true, start, true);
      assert_eq!(opening.share(start), 0.0);
      assert!(opening.share(after(50)) > 0.0 && opening.share(after(50)) < opening.share(after(100)));
      assert!(opening.passed(after(199)) < 1.0);
      assert_eq!(opening.share(after(200)), 1.0);
      assert_eq!(opening.share(after(5000)), 1.0);
      assert_eq!(opening.toward(true, after(80), true), opening);
      let half = opening.share(after(60));
      let turned = opening.toward(false, after(60), true);
      assert_eq!(turned.share(after(60)), half);
      assert_eq!(turned.share(after(260)), 0.0);
   }

   #[test]
   fn without_animation_the_bar_jumps() {
      let now = Instant::now();
      let open = Slide::CLOSED.toward(true, now, false);
      assert_eq!((open.share(now), open.passed(now)), (1.0, 1.0));
      let closed = open.toward(false, now, false);
      assert_eq!((closed.share(now), closed.passed(now)), (0.0, 1.0));
   }

   #[test]
   fn the_user_panel_covers_both_bars() {
      assert_eq!(panel_place(-72.0, 312.0, 0.0), [-72.0, 312.0]);
      let [left, wide] = panel_place(-72.0, 312.0, 72.0);
      assert_eq!([left, wide], [-144.0, 384.0]);
      assert_eq!(left + wide, -72.0 + 312.0);
   }

   #[test]
   fn the_folder_icon_follows_its_setting() {
      assert!([0, 1, 2].iter().all(|&open| !shows_icon(FolderIcon::Never, open)));
      assert!([0, 1, 2].iter().all(|&open| shows_icon(FolderIcon::Always, open)));
      assert_eq!([0, 1, 2, 3].map(|open| shows_icon(FolderIcon::SeveralOpen, open)), [false, false, true, true]);
   }

   #[test]
   fn a_borrowed_value_comes_back_even_after_a_panic() {
      let mut held = 5_usize;
      let at = &raw mut held;
      {
         let _put_back = unsafe { PutBack::emptied(at) };
         assert_eq!(unsafe { at.read() }, 0);
      }
      assert_eq!(unsafe { at.read() }, 5);
      let broke = panic::catch_unwind(AssertUnwindSafe(|| {
         let _put_back = unsafe { PutBack::emptied(at) };
         panic!("test");
      }));
      assert!(broke.is_err());
      assert_eq!(unsafe { at.read() }, 5);
   }

   #[test]
   fn the_first_look_only_remembers() {
      let rules = FolderRules {
         open_with_server: true,
         close_on_other_server: true,
         one_at_a_time: true,
         ..FolderRules::default()
      };
      SEEN.set(None);
      assert!(next(&rules, &folders(&[2]), 7, Some(IN_A), false).is_empty());
      assert!(next(&rules, &folders(&[2]), 7, Some(IN_A), false).is_empty());
      assert_eq!(next(&rules, &folders(&[2]), 7, Some(ALSO_IN_A), false), [(1, true), (2, false)]);
      assert_eq!(SEEN.with_borrow(Clone::clone), Some(Seen {
         rail:   7,
         server: Some(ALSO_IN_A),
         open:   vec![1],
      }));
      assert!(next(&rules, &folders(&[1]), 7, Some(ALSO_IN_A), false).is_empty());
      assert!(next(&rules, &folders(&[1, 2]), 8, Some(ALONE), false).is_empty());
   }
}
