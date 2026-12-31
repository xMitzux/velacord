use std::{
   cell::{
      Cell,
      RefCell,
   },
   ffi::c_void,
   mem::MaybeUninit,
   ptr,
   sync::{
      OnceLock,
      atomic::{
         AtomicUsize,
         Ordering,
      },
   },
   thread::LocalKey,
   time::{
      Duration,
      Instant,
   },
};

use phoenix_hook::image::Image;
use phoenix_runtime::{
   Edge,
   ScreenPart,
   lists::{
      self,
      SideList,
   },
};
use phoenix_sigs::locate::{
   rail,
   rail_entries::RailEntries,
   scroll::{
      self,
      HandleOfScroll,
   },
};

pub use self::buttons::{
   Button,
   remove,
   set,
};
use crate::{
   detour::{
      Original,
      function_at,
      guarded,
   },
   gpui::{
      self,
      BareBox,
      RawElement,
      Style,
      append_any,
      append_box,
      bare_box,
      chrome::faded,
      dress_box,
      gpui_px,
      line_up,
      pile_up,
      words_as_any,
   },
   host::{
      nth_word,
      put_word,
   },
   located::{
      self,
      ITEM_IN_RAIL,
      LazyMap,
      RAIL_ENTRIES,
      RAIL_LIST,
      RAIL_PILL,
   },
   mana_theme::{
      color_as_hsla,
      velacord_palette,
   },
   modal,
   presses::{
      self,
      WhenPressed,
   },
   redraw::{
      Target,
      redraw_somehow,
   },
   shape::{
      ABSOLUTE,
      CENTERED_ITEMS,
      POINTING_HAND,
      STARTING_ITEMS,
      holding,
      styled,
   },
   switches::Flag,
};

mod buttons;

type ListCall = unsafe extern "C" fn(
   out: *mut u8,
   rail: *mut u8,
   window: *mut c_void,
   app: *mut c_void,
) -> *mut u8;
type EntryCall = unsafe extern "C" fn(
   out: *mut RawElement,
   rail: *mut u8,
   index: usize,
   usize,
   usize,
   state: usize,
   window: usize,
   app: usize,
) -> *mut RawElement;
type MeasureCall = unsafe extern "C" fn(list: *mut u8);
type HandleCall = unsafe extern "C" fn() -> usize;
type SetOffsetCall = unsafe extern "C" fn(*const usize, f32, f32);
type MarkCall = unsafe extern "C" fn(*mut u8, *mut u8, usize, usize) -> *mut u8;

static LIST: Original<ListCall> = Original::new();
static ENTRY: Original<EntryCall> = Original::new();
static MARK_BUILD: Original<MarkCall> = Original::new();
static RAIL: OnceLock<rail::List> = OnceLock::new();
static MARK_STATE: OnceLock<usize> = OnceLock::new();
static SCROLL: OnceLock<HandleOfScroll> = OnceLock::new();
static MEASURE_AGAIN: Flag = Flag::off();
pub static ENTRIES: OnceLock<RailEntries> = OnceLock::new();

const HOME: usize = 0;
const CENTER_PACKED: u8 = 4;
const SEMIBOLD: f32 = 600.0;
const MOST_FLAT: usize = 400;
const ICON_SIDE_PX: f32 = 40.0;
const FLEX_DISPLAY: u8 = 1;
const LEAST_FOLDER: f32 = 48.0;
const ENTRY_PAD: f32 = 8.0;
const BESIDE_FOLDER: f32 = 4.0;
const MARK_PX: f32 = 4.0;
const MARK_BOTTOM: f32 = 6.0;
const MARK_SHARES: [f32; 4] = [0.0, 0.2, 0.5, 0.8];
const MARK_TOKENS: [&str; 2] = ["interactive-text-active", "text-strong"];
const TALL_SHARES: [f32; 4] = [0.0, 0.2, 0.5, 1.0];
const PILL_ID: usize = 8;
const MARK_UNREAD: u8 = 1;
const MARK_CHOSEN: u8 = 3;
const COLUMN: u8 = 1;
const OVERFLOW_VISIBLE: u8 = 0;
const LEAST_LIST: f32 = 200.0;
const LIST_FOOT: f32 = 16.0;
const WHITE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
const JUMP_WIDE: f32 = 44.0;
const JUMP_TALL: f32 = 20.0;
const JUMP_EDGE: f32 = 8.0;
const SEARCH_ROOM: f32 = 228.0;
const SEARCH_EDGE: f32 = 12.0;
const SEARCH_TALL: f32 = 36.0;
const SEARCH_FONT: f32 = 13.0;
const LEAST_FOR_SEARCH: f32 = 700.0;
const LINE_HEIGHT_PX: f32 = 18.0;
const LINE_WIDE: f32 = 2.0;
const HIDDEN_DISPLAY: u8 = 3;
const AUTO: u64 = 0xFFFF_FFFF;
const NEAR: f32 = 0.25;
const STILL_MOVING: Duration = Duration::from_millis(150);
const RELATIVE: u8 = 0;

thread_local! {
   static MARK: Cell<Option<(u8, u64)>> = const { Cell::new(None) };
   static LOOSE: Cell<Option<(u8, u64)>> = const { Cell::new(None) };
   static END: Cell<usize> = const { Cell::new(0) };
   static ROW: Cell<usize> = const { Cell::new(0) };
   static CHOSEN: Cell<usize> = const { Cell::new(0) };
   static CHOSEN_AT: Cell<usize> = const { Cell::new(0) };
   static MOVED: Cell<Option<Instant>> = const { Cell::new(None) };
   static OFFSET: Cell<f32> = const { Cell::new(0.0) };
   static MARKS: RefCell<Vec<Option<u8>>> = const { RefCell::new(Vec::new()) };
   static CHOSEN_ID: Cell<u64> = const { Cell::new(0) };
   static HELD: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
   static LENGTH: Cell<f32> = const { Cell::new(0.0) };
   static LATE: Cell<bool> = const { Cell::new(false) };
   static FOLLOW: Cell<bool> = const { Cell::new(false) };
   static AT_HOME: Cell<bool> = const { Cell::new(false) };
   static UNREAD: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
   static CELLS: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
}

const NO_ENTRY: usize = usize::MAX;

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
   match hook_rail(image, ix) {
      Ok(true) => {},
      Ok(false) => return,
      Err(why) => return log::warn!("server list: {why}, so plugins can't add any"),
   }
   install_mark(image, ix);
   match located::get("scroll::handle_of_scroll", || scroll::handle_of_scroll(ix)) {
      Ok(found) => {
         SCROLL.get_or_init(|| found);
      },
      Err(err) => {
         log::warn!("server list: {err}, the wide server bar does not follow the open server");
      },
   }
   match RAIL_ENTRIES.get(ix) {
      Ok(found) => {
         ENTRIES.get_or_init(|| found);
      },
      Err(err) => log::warn!("server list: {err}, servers cannot be hidden"),
   }
}

fn hook_rail(image: &Image<'static>, ix: &LazyMap<'_>) -> Result<bool, String> {
   if !gpui::can_append_any() {
      return Err("GPUI push primitives unavailable".to_owned());
   }
   let (list, place) = (RAIL_LIST.get(ix)?, ITEM_IN_RAIL.get(ix)?);
   let list = RAIL.get_or_init(|| list);
   let is_hooked = unsafe {
      LIST.at_builder(
         image,
         list.render,
         draw_whole_list,
         "drawing of the server list",
      ) && ENTRY.at_builder(image, place, item, "server list")
   };
   if is_hooked {
      log::info!("server list: following its entries at {place:#x}");
   }
   Ok(is_hooked)
}

pub fn ready() -> bool {
   LIST.is_hooked() && ENTRY.is_hooked()
}

pub fn filters() -> bool {
   ready() && ENTRIES.get().is_some()
}

pub fn measures() -> bool {
   filters() && SCROLL.get().is_some()
}

pub fn refilter() {
   measure_anew();
   invalidate();
}

pub fn measure_anew() {
   MEASURE_AGAIN.turn(true);
}

const unsafe fn read<T: Copy>(base: *const u8, offset: isize) -> T {
   unsafe { base.offset(offset).cast::<T>().read_unaligned() }
}

unsafe fn server_at(rail: *const u8, index: usize, at: &RailEntries) -> Option<u64> {
   unsafe {
      if index >= read::<usize>(rail, at.len) {
         return None;
      }
      let entries = read::<*const u8>(rail, at.entries);
      if entries.is_null() || !entries.addr().is_multiple_of(align_of::<u32>()) {
         return None;
      }
      let entry = entries.add(index.checked_mul(at.stride)?);
      if entry.cast::<u32>().read_unaligned() != at.guild_tag {
         return None;
      }
      let slot = read::<usize>(entry, at.payload);
      if slot >= read::<usize>(rail, at.guilds_len) {
         return None;
      }
      let guilds = read::<*const *const u8>(rail, at.guilds);
      if guilds.is_null() || !guilds.addr().is_multiple_of(align_of::<usize>()) {
         return None;
      }
      let guild = guilds.add(slot).read();
      if guild.is_null() || !guild.addr().is_multiple_of(align_of::<usize>()) {
         return None;
      }
      Some(read::<u64>(guild, at.guild_id))
   }
}

pub fn hides_row(rail: *const u8, index: usize) -> bool {
   if rail.is_null() || index == HOME || !lists::hides(SideList::Servers) {
      return false;
   }
   let Some(at) = ENTRIES.get() else {
      return false;
   };
   let hidden = guarded(|| {
      let listed = unsafe { server_at(rail, index, at) }
         .is_some_and(|server| lists::hidden(SideList::Servers, server));
      #[cfg(all(windows, x86_desktop))]
      let listed = listed || unsafe { crate::folders::hides_row(rail, index) };
      listed
   });
   hidden.unwrap_or(false)
}

fn shown_index(rail: *const u8, index: usize) -> usize {
   if hides_row(rail, index) {
      NO_ENTRY
   } else {
      index
   }
}

fn without_hidden<T>(rail: *mut u8, index: usize, draw: impl FnOnce() -> T) -> T {
   #[cfg(all(windows, x86_desktop))]
   return crate::folders::without_hidden(rail, index, draw);
   #[cfg(not(all(windows, x86_desktop)))]
   {
      let _ = (rail, index);
      draw()
   }
}

pub fn invalidate() {
   redraw_somehow(&[Target::ServerRail]);
}

unsafe fn measure_again(rail: *mut u8) -> bool {
   let found = RAIL.wait();
   unsafe {
      let list = rail.offset(found.field);
      let state = read::<*const u8>(list, 0);
      let is_free = !state.is_null()
         && state.addr().is_multiple_of(align_of::<usize>())
         && read::<usize>(state, found.borrow) == 0;
      if is_free {
         function_at::<MeasureCall>(found.measure_anew)(list);
      }
      is_free
   }
}

unsafe extern "C" fn draw_whole_list(
   out: *mut u8,
   rail: *mut u8,
   window: *mut c_void,
   app: *mut c_void,
) -> *mut u8 {
   #[cfg(any(x86_desktop, target_os = "macos"))]
   unsafe {
      crate::redraw::capture(Target::ServerRail, window);
      crate::redraw::remember_list_window(window);
   }
   #[cfg(all(windows, x86_desktop))]
   unsafe {
      if !app.is_null() {
         crate::redraw::watch_app(app.cast::<*mut c_void>().read());
      }
      crate::folders::follow(rail, app);
   }
   let draw = || crate::arrange::draw_bar(|| unsafe { LIST.function()(out, rail, window, app) });
   #[cfg(all(windows, x86_desktop))]
   let drawn = crate::folders::draw_rail(draw);
   #[cfg(not(all(windows, x86_desktop)))]
   let drawn = draw();
   let is_late = !rail.is_null() && MEASURE_AGAIN.turn(false) && !unsafe { measure_again(rail) };
   if is_late {
      MEASURE_AGAIN.turn(true);
   }
   #[cfg(all(windows, x86_desktop))]
   unsafe {
      crate::folders::add_bar(drawn, rail, window, app);
   }
   drawn
}

#[cfg(all(windows, x86_desktop))]
pub unsafe fn native_row(
   rail: *mut u8,
   index: usize,
   window: *mut c_void,
   app: *mut c_void,
) -> Option<RawElement> {
   let draw = ENTRY.known()?;
   let [window, app] = [window, app].map(<*mut c_void>::expose_provenance);
   let mut row = MaybeUninit::uninit();
   without_hidden(rail, index, || unsafe {
      draw(row.as_mut_ptr(), rail, index, 0, 0, 0, window, app)
   });
   Some(unsafe { row.assume_init() })
}

#[derive(Clone, Copy)]
struct Cells {
   place: Edge,
   bar:   f32,
   cell:  f32,
   icon:  f32,
}

impl Cells {
   fn now() -> Self {
      let bar = crate::arrange::server_bar();
      let icon = (ICON_SIDE_PX * crate::arrange::icons()).round();
      Self {
         place: crate::arrange::bar_place(),
         bar: crate::arrange::bar_height(),
         cell: icon + bar.spacing,
         icon,
      }
   }

   const fn flat(self) -> bool {
      matches!(self.place, Edge::Top | Edge::Bottom)
   }

   const fn axis(self) -> usize {
      if self.flat() { 0 } else { 1 }
   }
}

fn new_handle() -> usize {
   SCROLL
      .get()
      .map_or(0, |at| unsafe { function_at::<HandleCall>(at.make)() })
}

fn handle(held: &'static LocalKey<Cell<usize>>) -> usize {
   if held.get() == 0 {
      held.set(new_handle());
   }
   held.get()
}

fn cell_handle(index: usize) -> usize {
   CELLS.with_borrow_mut(|cells| {
      while cells.len() <= index {
         cells.push(new_handle());
      }
      cells[index]
   })
}

fn track(div: &mut BareBox, handle: usize) {
   let Some(at) = SCROLL.get().filter(|_| handle != 0) else {
      return;
   };
   let Some(interactivity) = modal::interactivity(div) else {
      return;
   };
   unsafe {
      if nth_word(interactivity, at.tracked) != 0 {
         return;
      }
      let strong = ptr::with_exposed_provenance_mut::<usize>(handle);
      strong.write(strong.read() + 1);
      put_word(interactivity, at.tracked, handle);
   }
}

pub fn track_end(div: &mut BareBox) {
   track(div, handle(&END));
}

fn bounds(handle: usize) -> Option<[f32; 4]> {
   let at = SCROLL.get().filter(|_| handle != 0)?;
   let found = unsafe {
      ptr::with_exposed_provenance::<u8>(handle)
         .add(at.bounds)
         .cast::<[f32; 4]>()
         .read_unaligned()
   };
   (found.iter().all(|value| value.is_finite()) && found[2] > 0.0 && found[3] > 0.0)
      .then_some(found)
}

fn span(handle: usize, axis: usize) -> Option<[f32; 2]> {
   let found = bounds(handle)?;
   Some([found[axis], found[axis] + found[axis + 2]])
}

fn offset(row: usize, axis: usize) -> f32 {
   let Some(at) = SCROLL.get().filter(|_| row != 0) else {
      return 0.0;
   };
   unsafe {
      let cell = ptr::with_exposed_provenance::<u8>(row)
         .add(at.cell.at)
         .cast::<*const u8>()
         .read_unaligned();
      if cell.is_null() {
         return 0.0;
      }
      cell.add(at.cell.point).cast::<[f32; 2]>().read_unaligned()[axis]
   }
}

fn scroll_by(row: usize, axis: usize, by: f32) {
   let Some(at) = SCROLL.get().filter(|_| row != 0) else {
      return;
   };
   unsafe {
      let held = ptr::with_exposed_provenance::<u8>(row);
      let cell = held.add(at.cell.at).cast::<*const u8>().read_unaligned();
      if cell.is_null() || cell.add(at.cell.borrow).cast::<isize>().read_unaligned() != 0 {
         return;
      }
      let mut point = cell.add(at.cell.point).cast::<[f32; 2]>().read_unaligned();
      let most = held.add(at.most).cast::<[f32; 2]>().read_unaligned()[axis].max(0.0);
      point[axis] = (point[axis] + by).clamp(-most, 0.0);
      function_at::<SetOffsetCall>(at.go)(&raw const row, point[0], point[1]);
   }
}

fn bring(shown: usize, axis: usize, always: bool) {
   let row = handle(&ROW);
   let (Some([start, end]), Some([first, last])) = (span(row, axis), span(shown, axis)) else {
      return;
   };
   if always || first < start || last > end {
      scroll_by(
         row,
         axis,
         f32::midpoint(start, end) - f32::midpoint(first, last),
      );
   }
}

fn chose(id: u64) {
   if CHOSEN_ID.replace(id) != id {
      FOLLOW.set(true);
      refilter();
   }
}

fn list_length(cells: Cells) -> f32 {
   if cells.flat() {
      let wide = crate::arrange::window_width();
      return if searching(wide) {
         wide - SEARCH_ROOM
      } else {
         wide
      };
   }
   match (span(handle(&ROW), 1), span(handle(&END), 1)) {
      (Some([top, _]), Some([_, end])) if end - top >= LEAST_LIST => end - top,
      _ => LEAST_LIST,
   }
}

fn searching(wide: f32) -> bool {
   crate::arrange::server_bar().search && wide >= LEAST_FOR_SEARCH && !discord_searches()
}

fn discord_searches() -> bool {
   AT_HOME.get()
      && crate::layout::piece(ScreenPart::Channels).is_none_or(|channels| !channels.hidden)
}

fn lend(index: usize) -> usize {
   let held = HELD.with_borrow(|held| held.get(index).copied().unwrap_or(0));
   if let Some(strong) = strong(held) {
      strong.fetch_add(1, Ordering::Relaxed);
   }
   held
}

fn strong(held: usize) -> Option<&'static AtomicUsize> {
   (held != 0 && held.is_multiple_of(align_of::<usize>()))
      .then(|| unsafe { &*ptr::with_exposed_provenance::<AtomicUsize>(held) })
}

fn keep(index: usize, given: usize) -> usize {
   let before = HELD.with_borrow_mut(|held| {
      if held.len() <= index {
         held.resize(index + 1, 0);
      }
      std::mem::replace(&mut held[index], given)
   });
   if before != given {
      refilter();
   }
   before
}

fn own_list(rail: *mut u8, [a3, a4, window, cx]: [usize; 4]) -> Option<RawElement> {
   let at = ENTRIES.get()?;
   let count = unsafe { read::<usize>(rail, at.len) }.min(MOST_FLAT);
   let fresh = HELD.with_borrow(|held| held.len() == count);
   let cells = Cells::now();
   let axis = cells.axis();
   let length = list_length(cells);
   if LENGTH.replace(length) != length || (LATE.get() && !crate::layout::resizing()) {
      if crate::layout::resizing() {
         LATE.set(true);
      } else {
         LATE.set(false);
         refilter();
      }
   }
   let follow = FOLLOW.replace(false);
   if follow {
      bring(CHOSEN_AT.get(), axis, false);
   }
   let mut row = if cells.flat() {
      modal::sideways("velacord-flat-servers", length, cells.bar)?
   } else {
      let mut column = modal::sideways("velacord-tall-servers", cells.bar, length)?;
      dress_box(&mut column, |s| {
         s.set(s.at.overflow.y, s.read(s.at.overflow.x));
         s.set(s.at.overflow.x, OVERFLOW_VISIBLE);
         s.set(s.at.flex.direction, COLUMN);
         s.set(s.at.flex.align, STARTING_ITEMS);
      });
      column
   };
   modal::block_mouse(&mut row);
   track(&mut row, handle(&ROW));
   let centered = crate::arrange::server_bar().centered;
   if centered {
      row = append_box(row, spring()?);
   }
   let offset = offset(handle(&ROW), axis);
   let step = (OFFSET.replace(offset) - offset).abs();
   if step > f32::EPSILON {
      MOVED.set(Some(Instant::now()));
   }
   let margin = length * NEAR;
   let scrolling =
      fresh && step < margin && MOVED.get().is_some_and(|at| at.elapsed() < STILL_MOVING);
   let near = span(handle(&ROW), axis).map_or([f32::MIN, f32::MAX], |[start, end]| {
      [start - margin, end + margin]
   });
   let mut skipped = false;
   let mut at_home = false;
   let mut marks = MARKS.take();
   if !scrolling {
      marks.clear();
   }
   marks.resize(count, None);
   let mut unread = UNREAD.take();
   unread.clear();
   let last = count.saturating_sub(1);
   for index in 0..count {
      if shown_index(rail, index) == NO_ENTRY {
         continue;
      }
      if scrolling
         && index != HOME
         && let Some(mark) = marks[index]
         && let Some([first, last]) = span(cell_handle(index), axis)
         && (last < near[0] || first > near[1])
      {
         if mark == MARK_UNREAD {
            unread.push(cell_handle(index));
         }
         row = append_box(row, empty_cell(cells, index, last - first)?);
         skipped = true;
         continue;
      }
      MARK.set(Some((0, 0)));
      let mut built = MaybeUninit::<RawElement>::uninit();
      let state = if fresh { lend(index) } else { 0 };
      let (_, entry) = crate::arrange::watch_entry(|| {
         without_hidden(rail, index, || unsafe {
            ENTRY.function()(built.as_mut_ptr(), rail, index, a3, a4, state, window, cx)
         })
      });
      let mut built = unsafe { built.assume_init() };
      let (mark, id) = MARK.take().unwrap_or_default();
      if cells.flat() && entry.line && index != HOME {
         if index < last {
            row = append_box(row, flat_line(cells)?);
         }
         let mut unused = bare_box()?;
         dress_box(&mut unused, |s| s.set(s.at.display, HIDDEN_DISPLAY));
         append_any(&mut unused, &mut built);
         row = append_box(row, unused);
         continue;
      }
      if index == HOME && !cells.flat() {
         #[cfg(all(windows, x86_desktop))]
         crate::folders::wrap_home(&raw mut built);
         buttons::put_below(&raw mut built);
      }
      let mut cell = if cells.flat() {
         flat_cell(cells, index, &mut built, entry)?
      } else {
         tall_cell(cells, index, &mut built, entry)?
      };
      #[cfg(all(windows, x86_desktop))]
      if index == HOME && cells.flat() {
         crate::folders::watch_home(&mut cell);
      }
      if let Some(mark) = cell_mark(cells, index, entry, mark) {
         cell = append_box(cell, mark);
      }
      if mark == MARK_CHOSEN && index == HOME {
         at_home = true;
         CHOSEN_ID.set(0);
      } else if mark == MARK_CHOSEN {
         chose(id);
         CHOSEN_AT.set(cell_handle(index));
      } else if mark == MARK_UNREAD && index != HOME {
         unread.push(cell_handle(index));
      }
      track(&mut cell, cell_handle(index));
      marks[index] = Some(mark);
      row = append_box(row, cell);
      if index == HOME && cells.flat() {
         row = holding(row, buttons::buttons_by_home());
      }
   }
   if centered {
      row = append_box(row, spring()?);
   }
   let mut whole = bare_box()?;
   dress_box(&mut whole, |s| {
      s.set(s.at.position, RELATIVE);
      s.set(s.at.display, FLEX_DISPLAY);
      s.set(s.at.flex.align, CENTERED_ITEMS);
      let size = if cells.flat() {
         [crate::arrange::window_width(), cells.bar]
      } else {
         [cells.bar, length]
      };
      for (side, px) in s.at.size.into_iter().zip(size) {
         s.length(side, gpui_px(px));
      }
   });
   whole = append_box(whole, row);
   let seen = if cells.flat() {
      length
   } else {
      length - LIST_FOOT
   };
   if let Some([start, _]) = span(handle(&ROW), axis) {
      let end = start + seen;
      let spans = unread
         .iter()
         .filter_map(|&held: &usize| Some((held, span(held, axis)?)));
      let (mut before, mut after) = (None, None);
      for (held, [first, last]) in spans {
         if last <= start {
            before = Some(held);
         } else if first >= end && after.is_none() {
            after = Some(held);
         }
      }
      for (side, held) in [before, after].into_iter().enumerate() {
         if let Some(held) = held
            && let Some(jump) = jump_mark(cells, side, held, seen)
         {
            whole = append_box(whole, jump);
         }
      }
   }
   UNREAD.set(unread);
   MARKS.set(marks);
   let moved = AT_HOME.replace(at_home) != at_home;
   if skipped || (moved && cells.flat() && crate::arrange::server_bar().search) {
      invalidate();
   }
   if cells.flat()
      && searching(crate::arrange::window_width())
      && let Some(field) = field_to_search(cells)
   {
      whole = append_box(whole, field);
   }
   gpui::box_as_any(whole)
}

fn spring() -> Option<BareBox> {
   let spring = styled(bare_box()?, |s| {
      let [above, right, below, left] = s.at.margin;
      s.lengths(&[right, below], gpui_px(0.0));
      s.lengths(&[above, left], AUTO);
   });
   Some(spring)
}

fn small_text(text: &str, color: [f32; 4], px: f32) -> Option<BareBox> {
   let mut label = styled(bare_box()?, |s| {
      s.letters([px, px + 3.0], color);
      if let Some(field) = s.at.text.weight {
         s.float(field, SEMIBOLD);
      }
   });
   let mut text = words_as_any(text)?;
   append_any(&mut label, &mut text).then_some(label)
}

fn centered_button(s: &Style, corners: f32) {
   s.lengths(&s.at.border.corners, gpui_px(corners));
   s.set(s.at.flex.justify, CENTER_PACKED);
   s.set(s.at.flex.align, CENTERED_ITEMS);
   s.set(s.at.cursor, POINTING_HAND);
}

fn jump_mark(cells: Cells, side: usize, held: usize, length: f32) -> Option<BareBox> {
   let along = |size: f32| [JUMP_EDGE, length - size - JUMP_EDGE][side];
   let across = |size: f32| (cells.bar - size) / 2.0;
   let [left, top] = if cells.flat() {
      [along(JUMP_WIDE), across(JUMP_TALL)]
   } else {
      [across(JUMP_WIDE), along(JUMP_TALL)]
   };
   let jump = gpui::flex(gpui::placed([left, top, JUMP_WIDE, JUMP_TALL])?)?;
   let mut jump = styled(jump, |s| {
      centered_button(s, JUMP_TALL / 2.0);
      s.plain_ground(color_as_hsla(velacord_palette().accent));
   });
   modal::block_mouse(&mut jump);
   presses::listen::<Jump>(&mut jump, held as u64);
   Some(append_box(jump, small_text("New", WHITE, buttons::FONT)?))
}

fn field_to_search(cells: Cells) -> Option<BareBox> {
   let palette = velacord_palette();
   let mut field = styled(line_up(0.0, false)?, |s| {
      centered_button(s, 8.0);
      s.float(s.at.flex.shrink, 0.0);
      s.length(s.at.size[0], gpui_px(SEARCH_ROOM - 2.0 * SEARCH_EDGE));
      s.length(s.at.size[1], gpui_px(SEARCH_TALL.min(cells.bar)));
      s.lengths(&[s.at.margin[1], s.at.margin[3]], gpui_px(SEARCH_EDGE));
      s.plain_ground(color_as_hsla(palette.raised_back));
   });
   #[cfg(all(windows, x86_desktop))]
   gpui::ground_on_hover(
      &mut field,
      "velacord-server-bar-search",
      color_as_hsla(palette.raised_back.mix(palette.text, 0.10)),
   );
   field = append_box(
      field,
      small_text(
         "Find or start a conversation",
         color_as_hsla(palette.quiet_text),
         SEARCH_FONT,
      )?,
   );
   presses::listen::<Search>(&mut field, 0);
   Some(field)
}

fn tall_cell(
   cells: Cells,
   index: usize,
   built: &mut RawElement,
   entry: crate::arrange::Entry,
) -> Option<BareBox> {
   let mut cell = pile_up(0.0)?;
   dress_box(&mut cell, |s| {
      s.float(s.at.flex.shrink, 0.0);
      s.set(s.at.position, RELATIVE);
      s.length(s.at.size[0], gpui_px(cells.bar));
      if index != HOME && !entry.line {
         s.length(
            s.at.padding[2],
            gpui_px(crate::arrange::extra_room().max(0.0)),
         );
         s.length(
            s.at.margin[2],
            gpui_px(crate::arrange::extra_room().min(0.0)),
         );
      }
   });
   append_any(&mut cell, built).then_some(cell)
}

fn empty_cell(cells: Cells, index: usize, long: f32) -> Option<BareBox> {
   let mut cell = bare_box()?;
   dress_box(&mut cell, |s| {
      s.float(s.at.flex.shrink, 0.0);
      let [wide, tall] = if cells.flat() {
         [long, cells.bar]
      } else {
         [cells.bar, long]
      };
      s.length(s.at.size[0], gpui_px(wide));
      s.length(s.at.size[1], gpui_px(tall));
      if !cells.flat() {
         s.length(
            s.at.margin[2],
            gpui_px(crate::arrange::extra_room().min(0.0)),
         );
      }
   });
   track(&mut cell, cell_handle(index));
   Some(cell)
}

fn mark_edge(cells: Cells, state: u8) -> Option<f32> {
   let shares = if cells.flat() {
      MARK_SHARES
   } else {
      TALL_SHARES
   };
   shares
      .get(usize::from(state))
      .filter(|share| **share > 0.0)
      .map(|share| {
         if cells.flat() {
            (cells.icon * share).round()
         } else {
            cells.icon * share
         }
      })
}

fn mark_color() -> [f32; 4] {
   thread_local! {
      static KNOWN: Cell<Option<(u32, [f32; 4])>> = const { Cell::new(None) };
   }
   let text = velacord_palette().text;
   let key = text.to_rgba_u32();
   if let Some((_, color)) = KNOWN.get().filter(|(known, _)| *known == key) {
      return color;
   }
   let color = color_as_hsla(
      MARK_TOKENS
         .iter()
         .find_map(|name| crate::mana_theme::token_value(name))
         .unwrap_or(text),
   );
   KNOWN.set(Some((key, color)));
   color
}

fn mark_round(cells: Cells, long: f32) -> f32 {
   if long < cells.icon {
      MARK_PX
   } else {
      MARK_PX + 1.0
   }
}

fn mark_face(cells: Cells, long: f32) -> Option<BareBox> {
   let mut mark = bare_box()?;
   dress_box(&mut mark, |s| {
      s.set(s.at.position, ABSOLUTE);
      let [wide, tall] = if cells.flat() {
         [long, MARK_PX]
      } else {
         [2.0 * mark_round(cells, long), long]
      };
      s.length(s.at.size[0], gpui_px(wide));
      s.length(s.at.size[1], gpui_px(tall));
      s.lengths(
         &s.at.border.corners,
         gpui_px(if cells.flat() {
            MARK_PX / 2.0
         } else {
            mark_round(cells, long)
         }),
      );
      s.plain_ground(mark_color());
   });
   Some(mark)
}

fn cell_mark(
   cells: Cells,
   index: usize,
   entry: crate::arrange::Entry,
   state: u8,
) -> Option<BareBox> {
   let long = mark_edge(cells, state)?;
   let mut mark = mark_face(cells, long)?;
   dress_box(&mut mark, |s| {
      if cells.flat() {
         let before = if entry.folder { BESIDE_FOLDER } else { 0.0 };
         s.length(
            s.at.inset[3],
            gpui_px(before + ((cells.cell - long) / 2.0).round()),
         );
         s.length(s.at.inset[2], gpui_px(MARK_BOTTOM));
         return;
      }
      let above = if index == HOME { 0.0 } else { ENTRY_PAD };
      let tall = entry.height.unwrap_or(cells.icon);
      s.length(s.at.inset[0], gpui_px(above + (tall - long) / 2.0));
      s.length(
         s.at.inset[if cells.place == Edge::Right { 1 } else { 3 }],
         gpui_px(MARK_PX - 2.0 * mark_round(cells, long)),
      );
   });
   Some(mark)
}

pub fn mark_loose(tile: &mut BareBox) {
   let Some((state, id)) = LOOSE.take() else {
      return;
   };
   let cells = Cells::now();
   if state == MARK_CHOSEN {
      chose(id);
      CHOSEN_AT.set(handle(&CHOSEN));
      track(tile, handle(&CHOSEN));
   }
   let Some(long) = mark_edge(cells, state) else {
      return;
   };
   let Some(mut mark) = mark_face(cells, long) else {
      return;
   };
   dress_box(&mut mark, |s| {
      let middle = (cells.icon - long) / 2.0;
      let middle = gpui_px(if cells.flat() { middle.round() } else { middle });
      let beside =
         gpui_px((cells.icon - cells.bar) / 2.0 + MARK_PX - 2.0 * mark_round(cells, long));
      match cells.place {
         Edge::Top | Edge::Bottom => {
            s.length(s.at.inset[3], middle);
            s.length(
               s.at.inset[2],
               gpui_px(MARK_BOTTOM - (cells.bar - cells.icon) / 2.0),
            );
         },
         Edge::Left => {
            s.length(s.at.inset[0], middle);
            s.length(s.at.inset[3], beside);
         },
         Edge::Right => {
            s.length(s.at.inset[0], middle);
            s.length(s.at.inset[1], beside);
         },
      }
   });
   if let Some(mut mark) = gpui::box_as_any(mark) {
      append_any(tile, &mut mark);
   }
}

fn flat_cell(
   cells: Cells,
   index: usize,
   built: &mut RawElement,
   entry: crate::arrange::Entry,
) -> Option<BareBox> {
   let mut holder = bare_box()?;
   dress_box(&mut holder, |s| {
      let pad = if index == HOME { 0.0 } else { ENTRY_PAD };
      s.set(
         s.at.position,
         if entry.folder { RELATIVE } else { ABSOLUTE },
      );
      s.length(s.at.inset[3], gpui_px(0.0));
      s.length(
         s.at.inset[0],
         gpui_px(if entry.folder {
            (cells.bar - (cells.icon + ENTRY_PAD).max(LEAST_FOLDER)) / 2.0 - pad
         } else {
            (cells.bar - entry.height.unwrap_or(cells.icon)) / 2.0 - pad
         }),
      );
      if !entry.folder {
         s.length(s.at.size[0], gpui_px(cells.cell));
      }
      s.set(s.at.display, FLEX_DISPLAY);
      if !entry.folder {
         s.set(s.at.flex.justify, CENTER_PACKED);
      }
   });
   append_any(&mut holder, built);
   let mut cell = bare_box()?;
   dress_box(&mut cell, |s| {
      s.float(s.at.flex.shrink, 0.0);
      s.set(s.at.position, RELATIVE);
      s.length(
         if entry.folder {
            s.at.min_size[0]
         } else {
            s.at.size[0]
         },
         gpui_px(cells.cell),
      );
      s.length(s.at.size[1], gpui_px(cells.bar));
      if entry.folder {
         s.lengths(&[s.at.padding[1], s.at.padding[3]], gpui_px(BESIDE_FOLDER));
      }
   });
   Some(append_box(cell, holder))
}

fn flat_line(cells: Cells) -> Option<BareBox> {
   let mut line = bare_box()?;
   dress_box(&mut line, |s| {
      s.float(s.at.flex.shrink, 0.0);
      s.length(s.at.size[0], gpui_px(LINE_WIDE));
      s.length(s.at.size[1], gpui_px((cells.icon * 0.8).round()));
      s.lengths(
         &[s.at.margin[1], s.at.margin[3]],
         gpui_px((LINE_HEIGHT_PX - LINE_WIDE) / 2.0),
      );
      s.lengths(&s.at.border.corners, gpui_px(LINE_WIDE / 2.0));
      s.plain_ground(faded(color_as_hsla(velacord_palette().text), 0.2));
   });
   Some(line)
}

const unsafe fn mark_id(mark: *const u8, state: usize) -> u64 {
   if state < PILL_ID + size_of::<u64>() {
      return 0;
   }
   unsafe { mark.add(PILL_ID).cast::<u64>().read_unaligned() }
}

unsafe extern "C" fn mark_detour(out: *mut u8, mark: *mut u8, a2: usize, a3: usize) -> *mut u8 {
   let (build, state) = (MARK_BUILD.function(), *MARK_STATE.wait());
   let loose = MARK.get().is_none();
   if (!loose || crate::arrange::own_bar()) && !mark.is_null() {
      let held = unsafe { mark.add(state) };
      let value = unsafe { held.read() };
      if usize::from(value) < MARK_SHARES.len() {
         let id = unsafe { mark_id(mark, state) };
         if loose {
            LOOSE.set(Some((value, id)));
         } else if value > 0 {
            MARK.set(Some((value, id)));
         }
         unsafe { held.write(0) };
      }
   }
   unsafe { build(out, mark, a2, a3) }
}

fn install_mark(image: &Image<'static>, ix: &LazyMap<'_>) {
   match RAIL_PILL.get(ix) {
      Ok(found) => {
         MARK_STATE.get_or_init(|| found.state);
         unsafe {
            MARK_BUILD.at_builder(image, found.build, mark_detour, "marks in the server list")
         };
      },
      Err(err) => log::warn!("server list: {err}, unread marks stay beside the icons"),
   }
}

unsafe extern "C" fn item(
   out: *mut RawElement,
   rail: *mut u8,
   index: usize,
   a3: usize,
   a4: usize,
   a5: usize,
   window: usize,
   app: usize,
) -> *mut RawElement {
   let original = ENTRY.function();
   if !crate::arrange::own_bar() || rail.is_null() {
      let held = HELD.with_borrow_mut(Vec::pop);
      if let Some(held) = held.filter(|held| *held != 0) {
         let mut unused = MaybeUninit::<RawElement>::uninit();
         unsafe {
            original(
               unused.as_mut_ptr(),
               rail,
               NO_ENTRY,
               a3,
               a4,
               held,
               window,
               app,
            )
         };
      }
      return entry(out, rail, index, [a3, a4, a5, window, app]);
   }
   if index == HOME
      && let Some(Some(row)) = guarded(|| own_list(rail, [a3, a4, window, app]))
   {
      unsafe { out.write(row) };
      return out;
   }
   let spare = if index < MOST_FLAT {
      keep(index, a5)
   } else {
      a5
   };
   let count = ENTRIES
      .get()
      .map_or(0, |at| unsafe { read::<usize>(rail, at.len) });
   if index + 1 == count
      && let Some(gone) =
         HELD.with_borrow_mut(|held| (held.len() > count).then(|| held.pop()).flatten())
   {
      refilter();
      let mut unused = MaybeUninit::<RawElement>::uninit();
      unsafe {
         original(
            unused.as_mut_ptr(),
            rail,
            NO_ENTRY,
            a3,
            a4,
            gone,
            window,
            app,
         )
      };
   }
   unsafe { original(out, rail, NO_ENTRY, a3, a4, spare, window, app) }
}

fn entry(
   out: *mut RawElement,
   rail: *mut u8,
   index: usize,
   [a3, a4, state, window, app]: [usize; 5],
) -> *mut RawElement {
   let shown = shown_index(rail.cast_const(), index);
   let draw = || unsafe { ENTRY.function()(out, rail, shown, a3, a4, state, window, app) };
   #[cfg(all(windows, x86_desktop))]
   let returned = crate::folders::paint_row(rail, shown, draw);
   #[cfg(all(windows, x86_desktop))]
   guarded(|| crate::folders::hold_low(rail, shown, returned));
   #[cfg(not(all(windows, x86_desktop)))]
   let returned = draw();
   if index == HOME && !returned.is_null() {
      #[cfg(all(windows, x86_desktop))]
      guarded(|| crate::folders::wrap_home(returned));
      guarded(|| buttons::put_below(returned));
   }
   returned
}

struct Jump;

impl WhenPressed for Jump {
   fn press(held: u64) {
      if let Ok(held) = usize::try_from(held) {
         bring(held, Cells::now().axis(), true);
         invalidate();
      }
   }
}

struct Search;

impl WhenPressed for Search {
   fn press(_: u64) {
      #[cfg(any(x86_desktop, target_os = "macos"))]
      crate::window_keys::replay_press(b"k");
   }
}
