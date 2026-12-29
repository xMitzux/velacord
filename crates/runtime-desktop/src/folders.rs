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
      ClosureTable,
      RawDiv,
      RawElement,
      W_FULL,
      gpui_px,
      keep_data,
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
   native_div,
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
const ABSOLUTE: u8 = 1;
const AUTO: u64 = 0xFFFF_FFFF;
const DISPLAY_FLEX: u8 = 1;
const COLUMN: u8 = 1;
const OVERFLOW_VISIBLE: u8 = 0;
const OVERFLOW_HIDDEN: u8 = 2;
const TILE_GAP: f32 = 8.0;
const OPEN_EXTRA: f32 = 9.0;
const HELD_LOW_FOR: Duration = Duration::from_millis(600);
const ROWS_SETTLE: Duration = Duration::from_millis(600);
const SLIDE_TIME: Duration = Duration::from_millis(200);
const FIRST_STEP: Duration = Duration::from_millis(16);
const MOST_STEP: Duration = Duration::from_millis(34);
const SET_WORDS: usize = SET_ITEMS as usize / size_of::<usize>() + 1;
const BUCKETS: usize = 16;
const GROUP: usize = 16;
const FREE_AT: usize = 7;
const FREE: u8 = 0xFF;
const MARKS: u8 = 0x80;

static PLACES: OnceLock<RailFolders> = OnceLock::new();
static SHOWN: OnceLock<ShownFn> = OnceLock::new();
static ROWS: OnceLock<(RowsFn, isize)> = OnceLock::new();
static RULES: Mutex<Option<FolderRules>> = Mutex::new(None);
static FRESH: AtomicBool = AtomicBool::new(false);
static FAILED: AtomicBool = AtomicBool::new(false);

thread_local! {
   static SEEN: RefCell<Option<Seen>> = const { RefCell::new(None) };
   static HOME_PRESSED: Cell<bool> = const { Cell::new(false) };
   static ASKED: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
   static FITS: Cell<bool> = const { Cell::new(false) };
   static SHELVES: RefCell<Vec<Shelf>> = const { RefCell::new(Vec::new()) };
   static MARK: Cell<u8> = const { Cell::new(0) };
   static ROW_LOOK: Cell<Option<bool>> = const { Cell::new(None) };
   static ROWS_MOVE_UNTIL: Cell<Option<Instant>> = const { Cell::new(None) };
   static LEFT: RefCell<Vec<LeftRow>> = const { RefCell::new(Vec::new()) };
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
   from:   f32,
   to:     f32,
   passed: f32,
   seen:   Option<Instant>,
}

impl Slide {
   const CLOSED: Self = Self::resting(0.0);
   const OPEN: Self = Self::resting(1.0);

   const fn resting(at: f32) -> Self {
      Self {
         from:   at,
         to:     at,
         passed: 1.0,
         seen:   None,
      }
   }

   fn moving(self) -> bool {
      self.passed < 1.0
   }

   fn share(self) -> f32 {
      let left = 1.0 - self.passed;
      (self.to - self.from).mul_add(1.0 - left.powi(3), self.from)
   }

   fn step(self, now: Instant) -> Self {
      let Some(seen) = self.seen.filter(|_| self.moving()) else {
         return Self { seen: None, ..self };
      };
      let gone = now.saturating_duration_since(seen).min(MOST_STEP);
      Self {
         passed: (self.passed + part(gone)).min(1.0),
         seen: Some(now),
         ..self
      }
   }

   fn toward(self, open: bool, now: Instant, animate: bool) -> Self {
      let to = if open { 1.0 } else { 0.0 };
      if !animate {
         return Self::resting(to);
      }
      if self.to == to {
         return self;
      }
      Self {
         from: self.share(),
         to,
         passed: part(FIRST_STEP),
         seen: Some(now),
      }
   }
}

fn part(time: Duration) -> f32 {
   time.as_secs_f32() / SLIDE_TIME.as_secs_f32()
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Shelf {
   folder: u64,
   open:   bool,
   alone:  bool,
   fresh:  bool,
   head:   Slide,
   body:   Slide,
}

impl Shelf {
   const fn with_bar(folder: u64) -> Self {
      Self {
         folder,
         open: true,
         alone: false,
         fresh: false,
         head: Slide::OPEN,
         body: Slide::OPEN,
      }
   }

   const fn alone(folder: u64) -> Self {
      Self {
         folder,
         open: true,
         alone: true,
         fresh: true,
         head: Slide::CLOSED,
         body: Slide::CLOSED,
      }
   }

   fn moving(&self) -> bool {
      self.fresh || self.head.moving() || self.body.moving()
   }

   fn step(&mut self, now: Instant) {
      self.head = self.head.step(now);
      self.body = self.body.step(now);
   }

   fn aim(&mut self, icon: bool, now: Instant, animate: bool) {
      self.body = self.body.toward(self.open, now, animate);
      self.head = self
         .head
         .toward(icon && (self.open || !self.alone), now, animate);
   }

   fn faded(&self) -> f32 {
      if self.alone { self.body.share() } else { 1.0 }
   }
}

fn arrange_shelves(
   shelves: &mut Vec<Shelf>,
   rows: &[(u64, bool)],
   icon: FolderIcon,
   shown: bool,
   now: Instant,
   animate: bool,
) -> bool {
   let count = rows.iter().filter(|(_, open)| *open).count();
   let icon = shows_icon(icon, count);
   let bar_there = shown && !shelves.is_empty();
   let mut changed = false;
   for shelf in &mut *shelves {
      shelf.step(now);
      let open = rows.contains(&(shelf.folder, true));
      if shelf.open != open {
         changed = true;
         shelf.open = open;
         shelf.alone = count > 0;
      } else if !open && count > 0 {
         shelf.alone = true;
      }
      shelf.aim(
         icon || (count == 0 && shelf.head.share() > 0.0),
         now,
         animate,
      );
   }
   for &(folder, open) in rows {
      if !open || shelves.iter().any(|shelf| shelf.folder == folder) {
         continue;
      }
      changed = true;
      let mut shelf = if animate && bar_there {
         Shelf::alone(folder)
      } else {
         Shelf::with_bar(folder)
      };
      if !shelf.alone {
         shelf.head = if icon { Slide::OPEN } else { Slide::CLOSED };
      }
      shelf.aim(icon, now, animate);
      shelves.push(shelf);
   }
   let before = shelves.len();
   shelves.retain(|shelf| {
      let known = rows.iter().any(|&(folder, _)| folder == shelf.folder);
      known && (shelf.open || (!shelf.alone && shown) || (animate && shelf.moving()))
   });
   shelves.sort_by_key(|shelf| rows.iter().position(|&(folder, _)| folder == shelf.folder));
   changed || before != shelves.len()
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

#[derive(Clone, Copy, Debug)]
struct LeftRow {
   folder: u64,
   open:   bool,
   closed: Option<Instant>,
   extra:  Slide,
}

fn follow_left(left: &mut Vec<LeftRow>, rows: &[(u64, bool)], now: Instant, animate: bool) {
   left.retain(|held| rows.iter().any(|&(folder, _)| folder == held.folder));
   for &(folder, open) in rows {
      let Some(held) = left.iter_mut().find(|held| held.folder == folder) else {
         left.push(LeftRow {
            folder,
            open,
            closed: None,
            extra: if open { Slide::OPEN } else { Slide::CLOSED },
         });
         continue;
      };
      if held.open != open {
         held.open = open;
         held.closed = (!open).then_some(now);
      }
      held.extra = if open {
         Slide::OPEN
      } else {
         held.extra.step(now).toward(false, now, animate)
      };
   }
}

fn low_height(left: &[LeftRow], folder: u64, now: Instant) -> Option<f32> {
   let held = left.iter().find(|held| held.folder == folder)?;
   let since = now.saturating_duration_since(held.closed?);
   (since < HELD_LOW_FOR).then(|| OPEN_EXTRA.mul_add(held.extra.share(), HEAD_PX))
}

#[repr(C, align(16))]
struct OneFolder {
   ids:   [u64; BUCKETS],
   marks: [u8; BUCKETS + GROUP],
}

impl OneFolder {
   fn holding(folder: u64, mark: u8) -> Self {
      let mut marks = [mark; BUCKETS + GROUP];
      marks[FREE_AT] = FREE;
      marks[FREE_AT + BUCKETS] = FREE;
      Self {
         ids: [folder; BUCKETS],
         marks,
      }
   }

   fn header(&self) -> [usize; SET_WORDS] {
      [
         self.marks.as_ptr().expose_provenance(),
         BUCKETS - 1,
         0,
         BUCKETS - 1,
      ]
   }
}

struct HeldOpen {
   at:   *mut [usize; SET_WORDS],
   held: [usize; SET_WORDS],
   one:  Box<OneFolder>,
}

impl HeldOpen {
   unsafe fn new(
      set: *mut u8,
      folder: u64,
      is_open: impl Fn(*const u8, *const u64) -> bool,
   ) -> Option<Self> {
      let at = set.cast::<[usize; SET_WORDS]>();
      let mut kept = Self {
         at,
         held: unsafe { at.read_unaligned() },
         one: Box::new(OneFolder::holding(folder, 0)),
      };
      for mark in std::iter::once(MARK.get()).chain(0..MARKS) {
         *kept.one = OneFolder::holding(folder, mark);
         unsafe { at.write_unaligned(kept.one.header()) };
         if is_open(set, &raw const folder) {
            MARK.set(mark);
            return Some(kept);
         }
      }
      None
   }
}

impl Drop for HeldOpen {
   fn drop(&mut self) {
      unsafe { self.at.write_unaligned(self.held) };
   }
}

struct Row {
   index:  usize,
   node:   *mut u8,
   folder: u64,
   open:   bool,
}

pub fn install(image: &Image<'static>, ix: &crate::located::LazyMap<'_>) {
   native_div::install(image);
   match crate::located::RAIL_FOLDERS.get(ix) {
      Ok(found) => {
         let detour = shown_detour as *const () as usize;
         if let Some(usual) =
            unsafe { crate::hook::<ShownFn>(image, found.shown, detour, "folder servers") }
         {
            let _ = SHOWN.set(usual);
            let _ = PLACES.set(found);
         }
      },
      Err(err) => log::warn!("folders: {err}, folder rules and the second server bar stay off"),
   }
   match crate::located::RAIL_ROWS.get(ix) {
      Ok(found) => {
         let detour = rows_detour as *const () as usize;
         if let Some(usual) =
            unsafe { crate::hook::<RowsFn>(image, found.draw, detour, "server list rows") }
         {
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
   let before = std::mem::replace(
      &mut *RULES.lock().unwrap_or_else(PoisonError::into_inner),
      rules,
   );
   if before == rules {
      return true;
   }
   if before.is_none() {
      FRESH.store(true, Ordering::Release);
   }
   FAILED.store(false, Ordering::Release);
   server_list::refilter();
   crate::accessories::invalidate_discord_windows();
   true
}

pub fn channel_drawn(channel: u64) {
   let follows_server = || {
      rules().is_some_and(|rules| {
         rules.close_on_other_server || rules.close_after_pick || rules.open_with_server
      })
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

unsafe fn list(
   base: *const u8,
   start: isize,
   len: isize,
   most: usize,
) -> Option<(*const u8, usize)> {
   let (start, len) = unsafe { (read::<*const u8>(base, start), read::<usize>(base, len)) };
   (!start.is_null() && start.addr().is_multiple_of(align_of::<usize>()) && len <= most)
      .then_some((start, len))
}

unsafe fn folder_at(
   at: &RailFolders,
   guild_id: isize,
   rail: *const u8,
   node: *const u8,
) -> Option<Folder> {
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
   let mut opened = match open
      .iter()
      .filter(|id| !before.open.contains(id))
      .collect::<Vec<_>>()
      .as_slice()
   {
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

fn next(
   rules: &FolderRules,
   folders: &[Folder],
   rail: usize,
   server: Option<u64>,
   home: bool,
) -> Vec<(u64, bool)> {
   let before = SEEN.take().filter(|before| before.rail == rail);
   if before.as_ref().is_none_or(|before| before.server != server) {
      ASKED.with_borrow_mut(Vec::clear);
   }
   let moves = before.map_or_else(Vec::new, |before| {
      decide(rules, folders, &before, server, home)
   });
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
   settle_rows(Instant::now());
   if FRESH.swap(false, Ordering::AcqRel) {
      SEEN.set(None);
   }
   let (Some(at), Some(rules)) = (PLACES.get(), rules()) else {
      SHELVES.with_borrow_mut(Vec::clear);
      return;
   };
   if rail.is_null() || cx.is_null() {
      return;
   }
   let moves = panic::catch_unwind(AssertUnwindSafe(|| unsafe {
      let folders = folders(at, rail)?;
      Some(next(
         &rules,
         &folders,
         rail.addr(),
         selected(at, rail),
         home,
      ))
   }));
   match moves {
      Ok(Some(moves)) if !moves.is_empty() => unsafe { apply(at, rail, cx, &moves) },
      Ok(_) => {},
      Err(_) => {
         log::warn!("folders: reading the server folders failed, nothing was opened or closed")
      },
   }
   if !rules.second_bar {
      SHELVES.with_borrow_mut(Vec::clear);
      return;
   }
   let rows = panic::catch_unwind(AssertUnwindSafe(|| {
      let rows = unsafe { folder_rows(at, rail) };
      rows
         .iter()
         .map(|row| (row.folder, row.open))
         .collect::<Vec<_>>()
   }));
   let rows = rows.unwrap_or_default();
   let now = Instant::now();
   LEFT.with_borrow_mut(|left| follow_left(left, &rows, now, rules.animate));
   let shown = ROOM.get() > 0.0;
   let changed = SHELVES.with_borrow_mut(|shelves| {
      arrange_shelves(shelves, &rows, rules.icon, shown, now, rules.animate)
   });
   if changed {
      server_list::measure_anew();
      crate::arrange::redraw_row();
   }
}

fn settle_rows(now: Instant) {
   let look = in_charge().map(|rules| rules.keep_icons);
   if ROW_LOOK.replace(look) != look {
      ROWS_MOVE_UNTIL.set(Some(now + ROWS_SETTLE));
   }
   if ROWS_MOVE_UNTIL.get().is_some_and(|until| now < until) {
      server_list::refilter();
   } else {
      ROWS_MOVE_UNTIL.set(None);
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
   let open = || SHELVES.with_borrow(|shelves| shelves.iter().any(|shelf| shelf.open));
   let slide = match in_charge() {
      Some(rules) => SLIDE.get().step(now).toward(open(), now, rules.animate),
      None => Slide::CLOSED,
   };
   SLIDE.set(slide);
   let room = (bar.unwrap_or(0.0) * slide.share()).round();
   let before = ROOM.replace(room);
   if slide.moving() || before != room {
      server_list::invalidate();
      crate::arrange::redraw_row();
      crate::user_panel::redraw();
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
      guilds_of(at, node).is_some_and(|guilds| {
         !guilds.is_empty()
            && guilds
               .iter()
               .all(|&guild| is_hidden(guild, entries.guild_id))
      })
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
         self
            .node
            .offset(self.at.guilds)
            .cast::<*const u8>()
            .write_unaligned(self.guilds);
         self
            .node
            .offset(self.at.guilds_len)
            .cast::<usize>()
            .write_unaligned(self.count);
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
      node
         .offset(at.guilds)
         .cast::<*const u8>()
         .write_unaligned(held._kept.as_ptr().cast());
      node
         .offset(at.guilds_len)
         .cast::<usize>()
         .write_unaligned(held._kept.len());
      Some(held)
   }
}

pub fn without_hidden<T>(rail: *mut u8, index: usize, draw: impl FnOnce() -> T) -> T {
   let thinned = panic::catch_unwind(AssertUnwindSafe(|| unsafe { thin(rail, index) }));
   let _put_back = thinned.ok().flatten();
   draw()
}

unsafe extern "C" fn rows_detour(
   asked: *mut *mut u8,
   rail: *mut u8,
   window: *mut c_void,
   cx: *mut c_void,
) -> usize {
   let (usual, index) = *ROWS.wait();
   let _ = panic::catch_unwind(AssertUnwindSafe(|| unsafe {
      skip_hidden(asked, rail, index)
   }));
   unsafe { usual(asked, rail, window, cx) }
}

unsafe fn skip_hidden(asked: *mut *mut u8, rail: *mut u8, at: isize) {
   if asked.is_null()
      || rail.is_null()
      || crate::arrange::own_bar()
      || !lists::hides(SideList::Servers)
   {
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

unsafe fn folder_row(at: &RailFolders, rail: *const u8, index: usize) -> Option<Row> {
   unsafe {
      let node = row_node(at, rail, index)?;
      if read::<usize>(node, 0) == SINGLE {
         return None;
      }
      let folder = read::<u64>(node, at.folder_id);
      let is_open = std::mem::transmute::<usize, OpenFn>(at.open);
      let open = is_open(rail.offset(at.expanded), &raw const folder);
      let guilds = guilds_of(at, node)?;
      let drawn =
         !guilds.is_empty() && guilds.iter().all(|&guild| sound(guild)) && !hides_row(rail, index);
      drawn.then_some(Row {
         index,
         node,
         folder,
         open,
      })
   }
}

unsafe fn folder_rows(at: &RailFolders, rail: *const u8) -> Vec<Row> {
   let count = server_list::ENTRIES
      .get()
      .and_then(|entries| unsafe { list(rail, entries.entries, entries.len, MOST_POSITIONS) })
      .map_or(0, |(_, count)| count);
   (0..count)
      .filter_map(|index| unsafe { folder_row(at, rail, index) })
      .collect()
}

pub fn draw_row<T>(rail: *mut u8, index: usize, draw: impl FnOnce() -> T) -> T {
   without_hidden(rail, index, || {
      let emptied =
         panic::catch_unwind(AssertUnwindSafe(|| unsafe { without_servers(rail, index) }));
      let _put_back = emptied.ok().flatten();
      draw()
   })
}

pub fn hold_low(rail: *mut u8, index: usize, built: *mut RawElement) {
   if rail.is_null() || built.is_null() || in_charge().is_none_or(|rules| rules.keep_icons) {
      return;
   }
   let now = Instant::now();
   if !LEFT.with_borrow(|left| {
      left
         .iter()
         .any(|held| low_height(left, held.folder, now).is_some())
   }) {
      return;
   }
   let Some(row) = PLACES
      .get()
      .and_then(|at| unsafe { folder_row(at, rail, index) })
   else {
      return;
   };
   let Some(tall) = LEFT.with_borrow(|left| low_height(left, row.folder, now)) else {
      return;
   };
   let Some(mut low) = raw_div() else {
      return;
   };
   style_div(&mut low, |s| {
      s.length(s.at.size[0], W_FULL);
      s.length(s.at.max_size[1], gpui_px(tall));
      s.set(s.at.overflow.x, OVERFLOW_HIDDEN);
      s.set(s.at.overflow.y, OVERFLOW_HIDDEN);
   });
   let mut inner = unsafe { ptr::read(built) };
   if push_any(&mut low, &mut inner) {
      write_any(low, built);
   } else {
      unsafe { ptr::write(built, inner) };
   }
}

unsafe fn without_servers(rail: *mut u8, index: usize) -> Option<PutBack> {
   let rules = in_charge()?;
   let at = PLACES.get()?;
   if rail.is_null() {
      return None;
   }
   unsafe {
      let row = folder_row(at, rail, index).filter(|row| row.open)?;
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
   let Some(at) = PLACES.get().filter(|_| in_charge().is_some()) else {
      return;
   };
   if room <= 0.0 || out.is_null() || rail.is_null() {
      return;
   }
   let built = panic::catch_unwind(AssertUnwindSafe(|| unsafe {
      second_bar(at, rail, window, cx, room)
   }));
   let joined = built
      .ok()
      .flatten()
      .is_some_and(|bar| unsafe { join(out, bar) });
   if !joined && !FAILED.swap(true, Ordering::AcqRel) {
      log::warn!("folders: the second server bar could not be drawn and stays off");
      server_list::refilter();
      crate::accessories::invalidate_discord_windows();
   }
}

unsafe fn join(out: *mut u8, bar: RawDiv) -> bool {
   let (Some(size), Some(mut row)) = (gpui::layout().map(|layout| layout.div.bytes), raw_div())
   else {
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
      s.float(s.at.flex.shrink, 0.0);
   });
   let row = push_div(push_div(row, servers), bar);
   unsafe { ptr::copy_nonoverlapping(row.as_ptr(), out, size) };
   true
}

unsafe fn second_bar(
   at: &RailFolders,
   rail: *mut u8,
   window: *mut c_void,
   cx: *mut c_void,
   room: f32,
) -> Option<RawDiv> {
   let bar = crate::arrange::rail_wide();
   let mut shelf = modal::sideways("velacord-folder-servers", bar, 0.0)?;
   style_div(&mut shelf, |s| {
      s.length(s.at.size[1], W_FULL);
      s.float(s.at.flex.shrink, 0.0);
      s.set(s.at.overflow.y, s.read(s.at.overflow.x));
      s.set(s.at.overflow.x, OVERFLOW_VISIBLE);
      s.set(s.at.flex.direction, COLUMN);
      s.set(s.at.flex.align, ALIGN_START);
   });
   modal::block_mouse(&mut shelf);
   let rows = unsafe { folder_rows(at, rail) };
   let shelves = SHELVES.with_borrow(Clone::clone);
   let mut moving = false;
   for held in &shelves {
      let Some(row) = rows.iter().find(|row| row.folder == held.folder) else {
         continue;
      };
      moving |= held.moving();
      shelf = push_div(shelf, unsafe {
         folder_cell(at, rail, row, held, bar, [window, cx])
      }?);
   }
   SHELVES.with_borrow_mut(|shelves| shelves.iter_mut().for_each(|shelf| shelf.fresh = false));
   if moving {
      server_list::invalidate();
   }
   let mut foot = raw_div()?;
   style_div(&mut foot, |s| {
      s.length(s.at.size[1], gpui_px(TILE_GAP));
      s.float(s.at.flex.shrink, 0.0);
   });
   shelf = push_div(shelf, foot);
   let mut holder = raw_div()?;
   style_div(&mut holder, |s| {
      s.set(s.at.display, DISPLAY_FLEX);
      s.float(s.at.flex.shrink, 0.0);
      s.length(s.at.size[0], gpui_px(room));
      s.length(s.at.size[1], W_FULL);
      s.length(s.at.padding[2], gpui_px(crate::arrange::under_list()));
      s.set(s.at.overflow.x, OVERFLOW_HIDDEN);
      s.set(s.at.overflow.y, OVERFLOW_HIDDEN);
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
      s.float(s.at.flex.shrink, 0.0);
      s.length(s.at.size[0], gpui_px(bar));
   });
   Some(cell)
}

unsafe fn folder_cell(
   at: &RailFolders,
   rail: *mut u8,
   row: &Row,
   shelf: &Shelf,
   bar: f32,
   [window, cx]: [*mut c_void; 2],
) -> Option<RawDiv> {
   let mut whole = cell(0.0, bar)?;
   let mut built = unsafe {
      let set = rail.offset(at.expanded);
      let is_open = std::mem::transmute::<usize, OpenFn>(at.open);
      let _closed = shelf
         .fresh
         .then(|| PutBack::emptied(set.offset(SET_ITEMS).cast::<usize>()));
      let _open = (!shelf.alone && !row.open)
         .then(|| HeldOpen::new(set, row.folder, |set, folder| is_open(set, folder)))
         .flatten();
      server_list::native_row(rail, row.index, window, cx)
   }?;
   let head = shelf.head.share();
   unsafe { start_card_at(&raw mut built, above_card(head)) };
   if !push_any(&mut whole, &mut built) {
      return None;
   }
   if head >= 1.0 {
      return Some(whole);
   }
   style_div(&mut whole, |s| {
      s.length(s.at.margin[0], gpui_px(HEAD_PX * (head - 1.0)))
   });
   let mut cell = cell(0.0, bar)?;
   style_div(&mut cell, |s| {
      s.set(s.at.overflow.x, OVERFLOW_HIDDEN);
      s.set(s.at.overflow.y, OVERFLOW_HIDDEN);
      s.length(
         s.at.margin[0],
         gpui_px(TILE_GAP * (1.0 - head) * shelf.faded()),
      );
   });
   Some(push_div(cell, whole))
}

fn above_card(head: f32) -> f32 {
   HEAD_PX.mul_add(1.0 - head, -TILE_GAP).max(0.0)
}

unsafe fn start_card_at(row: *mut RawElement, top: f32) {
   if top <= 0.0 {
      return;
   }
   let first =
      |div| unsafe { native_div::first_child(div).and_then(|child| native_div::div_in(child)) };
   let Some(card) = unsafe { native_div::div_in(row) }
      .and_then(first)
      .and_then(first)
   else {
      return;
   };
   unsafe {
      gpui::style_at(card, |s| {
         if s.read(s.at.position) == ABSOLUTE && s.read_solid_background().is_some() {
            s.length(s.at.inset[0], gpui_px(top));
            s.length(s.at.inset[2], gpui_px(0.0));
            s.length(s.at.size[1], AUTO);
         }
      });
   }
}

unsafe extern "C" fn shown_detour(window: *mut c_void, cx: *mut c_void, folder: *const u64) -> f32 {
   let usual = unsafe { SHOWN.wait()(window, cx, folder) };
   if in_charge().is_none() {
      return usual;
   }
   let known = |id: u64| {
      SHELVES
         .try_with(|shelves| {
            shelves
               .try_borrow()
               .ok()?
               .iter()
               .find(|shelf| shelf.folder == id)
               .map(Shelf::faded)
         })
         .ok()
         .flatten()
   };
   if folder.is_null() {
      usual
   } else {
      known(unsafe { folder.read_unaligned() }).unwrap_or(1.0)
   }
}

pub fn wrap_home(built: *mut RawElement) {
   if !rules().is_some_and(|rules| rules.close_on_home) {
      return;
   }
   let Some(mut holder) = v_stack(0.0) else {
      return;
   };
   style_div(&mut holder, |s| s.set(s.at.flex.align, ALIGN_CENTER));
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

static HOME_VTBL: ClosureTable = ClosureTable {
   drop_in_place: keep_data as *const c_void,
   size:          0,
   align:         1,
   run_once:      home_pressed as *const c_void,
   run_again:     home_pressed as *const c_void,
   call:          home_pressed as *const c_void,
   extra:         ptr::null(),
};

fn pressed(event: *mut u8, phase: u8, hit_area: *const c_void, window: *const c_void) -> bool {
   panic::catch_unwind(|| {
      phase == modal::PHASE_CAPTURE
         && modal::hovered(hit_area, window)
         && unsafe { modal::mouse_button(event.cast()) } == Some(MouseButton::Left)
   })
   .unwrap_or(false)
}

unsafe fn home_pressed(
   _data: *const u8,
   event: *mut u8,
   phase: u8,
   hit_area: *const c_void,
   window: *const c_void,
   _app: *mut u8,
) {
   if pressed(event, phase, hit_area, window) {
      HOME_PRESSED.set(true);
      server_list::invalidate();
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn the_card_starts_where_the_servers_do() {
      assert_eq!([1.0, 0.9, 0.5, 0.0].map(above_card), [0.0, 0.0, 20.0, 48.0]);
   }

   const IN_A: u64 = 11;
   const ALSO_IN_A: u64 = 12;
   const IN_B: u64 = 21;
   const ALONE: u64 = 90;

   fn folders(open: &[u64]) -> Vec<Folder> {
      [
         (1, vec![IN_A, ALSO_IN_A]),
         (2, vec![IN_B]),
         (3, vec![31, 32]),
      ]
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
         assert!(
            decide(
               &rules,
               &folders(&[1, 3]),
               &seen(Some(ALONE), &[1]),
               server,
               true
            )
            .is_empty()
         );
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
      assert_eq!(decide(&rules, &open, &before, Some(ALONE), false), [
         (1, false),
         (3, false)
      ]);
      assert_eq!(decide(&rules, &open, &before, None, false), [
         (1, false),
         (3, false)
      ]);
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
      assert_eq!(
         decide(&rules, &folders(&[1, 2]), &before, Some(IN_A), false),
         [(1, false)]
      );
      assert!(
         decide(
            &rules,
            &folders(&[2]),
            &seen(Some(ALONE), &[2]),
            Some(IN_A),
            false
         )
         .is_empty()
      );
   }

   #[test]
   fn a_closed_folder_opens_with_its_server() {
      let rules = FolderRules {
         open_with_server: true,
         ..FolderRules::default()
      };
      assert_eq!(
         decide(&rules, &folders(&[2]), &seen(None, &[2]), Some(IN_A), false),
         [(1, true)]
      );
      assert!(
         decide(
            &rules,
            &folders(&[1]),
            &seen(None, &[1]),
            Some(ALSO_IN_A),
            false
         )
         .is_empty()
      );
      let both = FolderRules {
         close_after_pick: true,
         ..rules
      };
      assert_eq!(
         decide(&both, &folders(&[]), &seen(None, &[]), Some(IN_A), false),
         [(1, true)]
      );
      assert_eq!(
         decide(&both, &folders(&[1]), &seen(None, &[1]), Some(IN_A), false),
         [(1, false)]
      );
   }

   #[test]
   fn a_folder_you_open_closes_the_others() {
      let rules = FolderRules {
         one_at_a_time: true,
         ..FolderRules::default()
      };
      let same = Some(ALONE);
      assert_eq!(
         decide(
            &rules,
            &folders(&[1, 2, 3]),
            &seen(same, &[1, 3]),
            same,
            false
         ),
         [(1, false), (3, false)]
      );
      assert!(
         decide(
            &rules,
            &folders(&[1, 3]),
            &seen(same, &[1, 2, 3]),
            same,
            false
         )
         .is_empty()
      );
      assert!(decide(&rules, &folders(&[1, 3]), &seen(same, &[]), same, false).is_empty());
      let with_server = FolderRules {
         open_with_server: true,
         ..rules
      };
      assert_eq!(
         decide(
            &with_server,
            &folders(&[2, 3]),
            &seen(same, &[2, 3]),
            Some(IN_A),
            false
         ),
         [(1, true), (2, false), (3, false)]
      );
   }

   #[test]
   fn home_closes_all_even_when_it_is_open() {
      let rules = FolderRules {
         close_on_home: true,
         ..FolderRules::default()
      };
      assert_eq!(
         decide(&rules, &folders(&[1, 2]), &seen(None, &[1, 2]), None, true),
         [(1, false), (2, false)]
      );
      assert!(decide(&rules, &folders(&[1, 2]), &seen(None, &[1, 2]), None, false).is_empty());
   }

   fn run(slide: Slide, from: Instant, ms: std::ops::RangeInclusive<u64>) -> Slide {
      ms.fold(slide, |slide, ms| {
         slide.step(from + Duration::from_millis(ms))
      })
   }

   #[test]
   fn the_bar_slides_open_and_closed() {
      let start = Instant::now();
      let opening = Slide::CLOSED.toward(true, start, true);
      assert!(opening.share() > 0.0 && opening.share() < 0.3);
      let early = run(opening, start, 1..=50);
      let later = run(early, start, 51..=100);
      assert!(opening.share() < early.share() && early.share() < later.share());
      assert!(run(opening, start, 1..=180).moving());
      let done = run(opening, start, 1..=190);
      assert_eq!((done.share(), done.moving()), (1.0, false));
      assert_eq!(early.toward(true, start, true), early);
      let turned = early.toward(false, start + Duration::from_millis(50), true);
      assert!(turned.share() < early.share() && turned.share() > 0.6 * early.share());
      assert_eq!(run(turned, start, 51..=240).share(), 0.0);
   }

   #[test]
   fn a_slow_frame_does_not_skip_the_slide() {
      let start = Instant::now();
      let after = Slide::CLOSED
         .toward(true, start, true)
         .step(start + Duration::from_millis(900));
      assert!(after.moving() && after.share() < 0.6);
   }

   #[test]
   fn without_animation_the_bar_jumps() {
      let now = Instant::now();
      let open = Slide::CLOSED.toward(true, now, false);
      assert_eq!((open.share(), open.moving()), (1.0, false));
      let closed = open.toward(false, now, false);
      assert_eq!((closed.share(), closed.moving()), (0.0, false));
   }

   struct Bar {
      shelves: Vec<Shelf>,
      now:     Instant,
      icon:    FolderIcon,
      animate: bool,
   }

   impl Bar {
      fn new(icon: FolderIcon, animate: bool) -> Self {
         Self {
            shelves: Vec::new(),
            now: Instant::now(),
            icon,
            animate,
         }
      }

      fn draw(&mut self, open: &[u64], shown: bool, frames: usize) -> bool {
         let rows = [1, 2, 3].map(|id| (id, open.contains(&id)));
         let mut changed = false;
         for _ in 0..frames {
            self.now += Duration::from_millis(8);
            changed |= arrange_shelves(
               &mut self.shelves,
               &rows,
               self.icon,
               shown,
               self.now,
               self.animate,
            );
            self
               .shelves
               .iter_mut()
               .for_each(|shelf| shelf.fresh = false);
         }
         changed
      }

      fn ids(&self) -> Vec<u64> {
         self.shelves.iter().map(|shelf| shelf.folder).collect()
      }
   }

   #[test]
   fn the_first_folder_comes_and_goes_with_the_bar() {
      let mut bar = Bar::new(FolderIcon::Always, true);
      assert!(bar.draw(&[2], false, 1));
      assert_eq!(bar.shelves, [Shelf::with_bar(2)]);
      assert!(!bar.draw(&[2], true, 40));
      assert!(bar.draw(&[], true, 1));
      assert_eq!(
         (
            bar.ids(),
            bar.shelves[0].faded(),
            bar.shelves[0].head.share()
         ),
         (vec![2], 1.0, 1.0)
      );
      bar.draw(&[], true, 60);
      assert_eq!(bar.ids(), [2]);
      assert!(bar.draw(&[], false, 1));
      assert!(bar.shelves.is_empty());
   }

   #[test]
   fn another_folder_grows_and_shrinks_inside_the_bar() {
      let mut bar = Bar::new(FolderIcon::Always, true);
      bar.draw(&[2], false, 1);
      assert!(bar.draw(&[1, 2], true, 1));
      assert_eq!(bar.ids(), [1, 2]);
      assert!(bar.shelves[0].alone && bar.shelves[0].head.share() < 1.0);
      bar.draw(&[1, 2], true, 10);
      let half = bar.shelves[0].faded();
      assert!(half > 0.0 && half < 1.0);
      bar.draw(&[1, 2], true, 40);
      assert_eq!(
         (bar.shelves[0].faded(), bar.shelves[0].moving()),
         (1.0, false)
      );
      bar.draw(&[2], true, 10);
      assert_eq!(bar.ids(), [1, 2]);
      assert!(bar.shelves[0].faded() < 1.0 && bar.shelves[1].faded() == 1.0);
      assert!(bar.draw(&[2], true, 40));
      assert_eq!(bar.ids(), [2]);
   }

   #[test]
   fn a_closed_folder_stays_low_until_discord_is_done() {
      let start = Instant::now();
      let mut left = Vec::new();
      follow_left(&mut left, &[(1, true), (2, false)], start, true);
      assert_eq!(
         (low_height(&left, 1, start), low_height(&left, 2, start)),
         (None, None)
      );
      let mut now = start;
      let mut last = f32::MAX;
      for _ in 0..50 {
         now += Duration::from_millis(8);
         follow_left(&mut left, &[(1, false), (2, false)], now, true);
         let tall = low_height(&left, 1, now).unwrap();
         assert!(tall <= last && tall >= HEAD_PX && tall <= HEAD_PX + OPEN_EXTRA);
         last = tall;
      }
      assert_eq!((last, low_height(&left, 2, now)), (HEAD_PX, None));
      assert_eq!(low_height(&left, 1, now + HELD_LOW_FOR), None);
      follow_left(&mut left, &[(1, true)], now, true);
      assert_eq!((left.len(), low_height(&left, 1, now)), (1, None));
   }

   #[test]
   fn swapping_folders_moves_both() {
      let mut bar = Bar::new(FolderIcon::Always, true);
      bar.draw(&[1], false, 1);
      bar.draw(&[3], true, 8);
      assert_eq!(bar.ids(), [1, 3]);
      assert!(
         bar.shelves
            .iter()
            .all(|shelf| shelf.alone && shelf.moving())
      );
      bar.draw(&[3], true, 40);
      assert_eq!(bar.ids(), [3]);
   }

   #[test]
   fn without_animation_folders_come_and_go_at_once() {
      let mut bar = Bar::new(FolderIcon::Always, false);
      bar.draw(&[1, 2], false, 1);
      assert_eq!(bar.shelves, [Shelf::with_bar(1), Shelf::with_bar(2)]);
      bar.draw(&[2], true, 1);
      assert_eq!(bar.ids(), [2]);
      bar.draw(&[], true, 1);
      assert_eq!((bar.ids(), bar.shelves[0].head.share()), (vec![2], 1.0));
      bar.draw(&[], false, 1);
      assert!(bar.shelves.is_empty());
   }

   #[test]
   fn the_icon_slides_in_with_a_second_folder() {
      let mut bar = Bar::new(FolderIcon::SeveralOpen, true);
      bar.draw(&[1], false, 1);
      assert_eq!(bar.shelves[0].head.share(), 0.0);
      bar.draw(&[1, 2], true, 8);
      assert!(bar.shelves[0].head.moving() && bar.shelves[1].head.moving());
      bar.draw(&[1, 2], true, 40);
      assert!(bar.shelves.iter().all(|shelf| shelf.head.share() == 1.0));
      let mut never = Bar::new(FolderIcon::Never, true);
      never.draw(&[1], false, 1);
      never.draw(&[1, 2], true, 40);
      assert!(never.shelves.iter().all(|shelf| shelf.head.share() == 0.0));
   }

   fn finds(set: *const u8, folder: *const u64, mark: u8, start: usize) -> bool {
      let [marks, mask, _, count] = unsafe { set.cast::<[usize; SET_WORDS]>().read() };
      let (marks, folder) = (ptr::with_exposed_provenance::<u8>(marks), unsafe {
         folder.read()
      });
      if count == 0 {
         return false;
      }
      let group = (0..GROUP)
         .map(|at| unsafe { marks.add((start & mask) + at).read() })
         .collect::<Vec<_>>();
      assert!(group.contains(&FREE));
      group.iter().enumerate().any(|(at, &held)| {
         let slot = ((start & mask) + at) & mask;
         held == mark && unsafe { marks.cast::<u64>().sub(slot + 1).read() } == folder
      })
   }

   #[test]
   fn a_folder_held_open_is_found_from_every_place() {
      for start in 0..64 {
         let mut set = [1_usize, 2, 3, 4];
         let at = (&raw mut set).cast::<u8>();
         let mark = u8::try_from(start).unwrap() * 2 + 1;
         let held = unsafe { HeldOpen::new(at, 77, |set, id| finds(set, id, mark, start)) };
         assert!(held.is_some());
         let other = 5_u64;
         assert!(!finds(at, &raw const other, mark, start));
         drop(held);
         assert_eq!(set, [1, 2, 3, 4]);
      }
      let mut set = [1_usize, 2, 3, 4];
      let at = (&raw mut set).cast::<u8>();
      assert!(unsafe { HeldOpen::new(at, 77, |_, _| false) }.is_none());
      assert_eq!(set, [1, 2, 3, 4]);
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
      assert!(
         [0, 1, 2]
            .iter()
            .all(|&open| !shows_icon(FolderIcon::Never, open))
      );
      assert!(
         [0, 1, 2]
            .iter()
            .all(|&open| shows_icon(FolderIcon::Always, open))
      );
      assert_eq!(
         [0, 1, 2, 3].map(|open| shows_icon(FolderIcon::SeveralOpen, open)),
         [false, false, true, true]
      );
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
      assert_eq!(next(&rules, &folders(&[2]), 7, Some(ALSO_IN_A), false), [
         (1, true),
         (2, false)
      ]);
      assert_eq!(
         SEEN.with_borrow(Clone::clone),
         Some(Seen {
            rail:   7,
            server: Some(ALSO_IN_A),
            open:   vec![1],
         })
      );
      assert!(next(&rules, &folders(&[1]), 7, Some(ALSO_IN_A), false).is_empty());
      assert!(next(&rules, &folders(&[1, 2]), 8, Some(ALONE), false).is_empty());
   }
}
