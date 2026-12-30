use std::{
   cell::{
      Cell,
      RefCell,
   },
   collections::{
      HashMap,
      HashSet,
   },
   ffi::c_void,
   mem::MaybeUninit,
   panic,
   ptr,
   sync::{
      Arc,
      LazyLock,
      Mutex,
      OnceLock,
      PoisonError,
      atomic::{
         AtomicBool,
         AtomicU64,
         Ordering,
      },
      mpsc::Sender,
   },
   time::{
      Duration,
      Instant,
   },
};

use phoenix_hook::image::Image;
use phoenix_runtime::lists::{
   DmEvent,
   DmHeading,
   DmLayout,
   HeadingAction,
   RuleError,
};
use phoenix_sigs::locate::dm_list::DmList;

use crate::{
   detour::{
      Original,
      function_at,
      guarded,
   },
   gpui::{
      self,
      BareBox,
      ClosureTable,
      RawElement,
      append_any,
      append_box,
      argb_as_hsla,
      bare_box,
      chrome::faded,
      gpui_px,
      pile_up,
      share_done,
      store_any,
      words_as_any,
   },
   located::{
      self,
      LazyMap,
      OrWarn as _,
   },
   mana_theme::{
      color_as_hsla,
      velacord_palette,
   },
   modal::{
      self,
      MouseButton,
   },
   switches::Counter,
   threads,
};

pub const MOST_HEADINGS: usize = 64;
pub const MOST_ORDERED: usize = 2000;
pub const MOST_HIDDEN: usize = 2000;
pub const MOST_TITLE_CHARS: usize = 64;

const MOST_TOP: usize = 64;
const MOST_CHANNELS: usize = 100_000;
const NO_DM: u32 = u32::MAX;
const REST: u16 = u16::MAX;
const NO_MENU: u64 = u64::MAX;
const MENU_FRESH: Duration = Duration::from_secs(2);
const FONT_HEIGHT: f32 = 12.0;
const LINE_HEIGHT_PX: f32 = 16.0;
const ARROW_PX: f32 = 12.0;
const SEMIBOLD: f32 = 600.0;
const PAD_TOP: f32 = 16.0;
const PAD_BOTTOM: f32 = 4.0;
const PAD_SIDE: f32 = 8.0;
const ROOM_BETWEEN: f32 = 4.0;
const MENU_FONT_PX: f32 = 13.0;
const MENU_LINE_PX: f32 = 18.0;
const MENU_PAD_Y: f32 = 6.0;
const MENU_PAD_X: f32 = 8.0;
const MENU_INSET: f32 = 4.0;
const MENU_RADIUS: f32 = 4.0;
const RULE_PX: f32 = 1.0;
const RULE_PAD_TOP: f32 = 12.0;
const MEDIUM: f32 = 500.0;
const MENU_ITEMS: [(&str, &str, HeadingAction); 5] = [
   ("velacord-dm-menu-0", "Rename", HeadingAction::Rename),
   (
      "velacord-dm-menu-1",
      "Change color",
      HeadingAction::ChangeColor,
   ),
   ("velacord-dm-menu-2", "Move up", HeadingAction::MoveUp),
   ("velacord-dm-menu-3", "Move down", HeadingAction::MoveDown),
   (
      "velacord-dm-menu-4",
      "Delete category",
      HeadingAction::Delete,
   ),
];
const OPEN_ARROW: &str = "icons/ChevronSmallDown.svg";
const SHUT_ARROW: &str = "icons/ChevronSmallRight.svg";

type RowCall = unsafe extern "C" fn(
   *mut RawElement,
   *mut u8,
   *mut u8,
   usize,
   *mut u8,
   *mut u8,
   *const usize,
) -> *mut RawElement;
type ChannelsCall = unsafe extern "Rust" fn(*mut u8, usize) -> (usize, usize);
type LookupCall = unsafe extern "Rust" fn(*mut u8, *mut u8, usize, usize) -> (u64, u64);

struct Lists {
   lookup:   LookupCall,
   channels: ChannelsCall,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Slot {
   dm:    u32,
   first: u32,
   lead:  u16,
   tail:  u16,
}

impl Slot {
   const EMPTY: Self = Self {
      dm:    NO_DM,
      first: 0,
      lead:  0,
      tail:  0,
   };

   const fn plain(self) -> bool {
      self.lead == 0 && self.tail == 0
   }
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Layout {
   slots: Vec<Slot>,
   heads: Vec<u16>,
}

#[derive(Default)]
struct Cache {
   version: u64,
   ids:     Vec<u64>,
   offset:  Option<usize>,
   plan:    Option<Arc<DmLayout>>,
   layout:  Layout,
}

static ROW: Original<RowCall> = Original::new();
static LISTS: OnceLock<Lists> = OnceLock::new();
static ACTIVE: AtomicBool = AtomicBool::new(false);
static VERSION: Counter = Counter::from(1);
static PLAN: Mutex<Option<Arc<DmLayout>>> = Mutex::new(None);
static WATCH: AtomicBool = AtomicBool::new(false);
static MENU: AtomicU64 = AtomicU64::new(NO_MENU);
static PICKED: Mutex<Option<(u64, Instant)>> = Mutex::new(None);
static OPENED: AtomicU64 = AtomicU64::new(NO_MENU);

thread_local! {
   static CACHE: RefCell<Cache> = RefCell::new(Cache::default());
   static MENU_DRAWN: Cell<bool> = const { Cell::new(false) };
}

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
   if !gpui::can_append_any() {
      log::warn!("dm list: GPUI push primitives unavailable, the DM list stays as it is");
      return;
   }
   let found = located::DM_LIST.get(ix);
   let Some(DmList {
      row,
      lookup,
      channels,
      ..
   }) = found.or_warn("dm list", "the DM list stays as it is")
   else {
      return;
   };
   LISTS.get_or_init(|| {
      Lists {
         lookup:   function_at(lookup),
         channels: function_at(channels),
      }
   });
   if unsafe { ROW.at_builder(image, row, row_detour, "rows of the DM list") } {
      log::info!(
         "dm list: hooked the rows @ {row:#x} (lookup {lookup:#x}, channels {channels:#x})"
      );
   }
}

#[must_use]
pub fn hooked() -> bool {
   ROW.is_hooked()
}

fn clean(mut plan: DmLayout) -> Result<DmLayout, RuleError> {
   if plan.headings.len() > MOST_HEADINGS
      || plan.order.len() > MOST_ORDERED
      || plan.hidden.len() > MOST_HIDDEN
   {
      return Err(RuleError::TooMany);
   }
   plan.hidden.sort_unstable();
   plan.hidden.dedup();
   let mut seen = HashSet::with_capacity(plan.order.len());
   plan.order.retain(|id| seen.insert(*id));
   let mut ids = HashSet::with_capacity(plan.headings.len());
   plan
      .headings
      .retain(|heading| heading.id != NO_MENU && ids.insert(heading.id));
   for heading in &mut plan.headings {
      heading.at = heading.at.min(plan.order.len());
      let title = heading
         .title
         .chars()
         .filter(|c| !c.is_control())
         .collect::<String>();
      heading.title = title.trim().chars().take(MOST_TITLE_CHARS).collect();
   }
   plan.headings.sort_by_key(|heading| heading.at);
   Ok(plan)
}

pub fn set_plan(plan: DmLayout) -> Result<(), RuleError> {
   let plan = clean(plan)?;
   let empty = plan.hidden.is_empty() && plan.order.is_empty() && plan.headings.is_empty();
   let mut held = PLAN.lock().unwrap_or_else(PoisonError::into_inner);
   if held.as_deref() == Some(&plan) || held.is_none() && empty {
      return Ok(());
   }
   *held = (!empty).then(|| Arc::new(plan));
   ACTIVE.store(held.is_some(), Ordering::Release);
   VERSION.step();
   drop(held);
   redraw();
   Ok(())
}

pub fn watch(on: bool) {
   if WATCH.swap(on, Ordering::AcqRel) != on {
      if !on {
         MENU.store(NO_MENU, Ordering::Release);
         OPENED.store(NO_MENU, Ordering::Release);
         *PICKED.lock().unwrap_or_else(PoisonError::into_inner) = None;
      }
      redraw();
   }
}

pub fn menu_opened() {
   let pressed = PICKED
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .take()
      .filter(|(_, at)| at.elapsed() <= MENU_FRESH)
      .map_or(NO_MENU, |(channel, _)| channel);
   OPENED.store(pressed, Ordering::Release);
}

#[must_use]
pub fn picked() -> Option<u64> {
   Some(OPENED.load(Ordering::Acquire)).filter(|&channel| channel != NO_MENU)
}

fn send(event: DmEvent) {
   static EVENTS: LazyLock<Option<Sender<DmEvent>>> = LazyLock::new(|| {
      threads::queue("velacord-dm-list", phoenix_runtime::wasm_dm_event)
         .or_warn("dm list: no thread for heading events", "")
   });
   crate::context_menu::thaw(None);
   if EVENTS
      .as_ref()
      .is_some_and(|events| events.send(event).is_err())
   {
      log::warn!("dm list: the heading event thread is gone");
   }
}

fn toggle(id: u64) {
   let mut held = PLAN.lock().unwrap_or_else(PoisonError::into_inner);
   let Some(plan) = held.as_mut() else {
      return;
   };
   let plan = Arc::make_mut(plan);
   let Some(heading) = plan.headings.iter_mut().find(|heading| heading.id == id) else {
      return;
   };
   heading.collapsed = !heading.collapsed;
   let collapsed = heading.collapsed;
   VERSION.step();
   drop(held);
   send(DmEvent::Toggled { id, collapsed });
   log::info!(
      "dm list: heading {id} is now {}",
      if collapsed { "collapsed" } else { "open" }
   );
   redraw();
}

fn redraw() {
   crate::redraw::now(crate::redraw::Target::DmList);
}

fn remember_view(window: *mut u8) {
   thread_local! {
      static SEEN: Cell<Option<crate::redraw::EntityNumber>> = const { Cell::new(None) };
   }
   if let Some(view) = unsafe { crate::redraw::view_on_screen(window.cast()) }
      && SEEN.replace(Some(view)) != Some(view)
   {
      crate::redraw::register(crate::redraw::Target::DmList, view);
   }
}

enum Item {
   Head(u16),
   Dm(u32),
}

fn arrange(ids: &[u64], plan: &DmLayout) -> Layout {
   let position = ids
      .iter()
      .enumerate()
      .map(|(at, id)| (*id, at))
      .collect::<HashMap<u64, usize>>();
   let hidden = |id: u64| plan.hidden.binary_search(&id).is_ok();
   let mut used = ids.iter().map(|id| hidden(*id)).collect::<Vec<bool>>();
   let mut items = Vec::with_capacity(ids.len() + plan.headings.len() + 1);
   let mut heading = 0;
   let mut shut = false;
   for step in 0..=plan.order.len() {
      while let Some(next) = plan.headings.get(heading).filter(|next| next.at <= step) {
         items.push(Item::Head(u16::try_from(heading).unwrap_or(REST)));
         shut = next.collapsed;
         heading += 1;
      }
      if let Some(&at) = plan.order.get(step).and_then(|id| position.get(id))
         && !used[at]
      {
         used[at] = true;
         if !shut {
            items.push(Item::Dm(u32::try_from(at).unwrap_or(NO_DM)));
         }
      }
   }
   if !plan.headings.is_empty() && used.contains(&false) {
      items.push(Item::Head(REST));
   }
   for (at, used) in used.iter().enumerate() {
      if !used {
         items.push(Item::Dm(u32::try_from(at).unwrap_or(NO_DM)));
      }
   }
   pack(ids.len(), &items)
}

fn pack(count: usize, items: &[Item]) -> Layout {
   let mut layout = Layout {
      slots: vec![Slot::EMPTY; count],
      heads: Vec::new(),
   };
   let mut next = 0;
   let mut first = 0;
   for item in items {
      match *item {
         Item::Head(heading) => layout.heads.push(heading),
         Item::Dm(dm) => {
            let Some(slot) = layout.slots.get_mut(next) else {
               break;
            };
            *slot = Slot {
               dm,
               first: u32::try_from(first).unwrap_or(0),
               lead: u16::try_from(layout.heads.len() - first).unwrap_or(0),
               tail: 0,
            };
            next += 1;
            first = layout.heads.len();
         },
      }
   }
   let trailing = u16::try_from(layout.heads.len() - first).unwrap_or(0);
   if trailing > 0 {
      if let Some(last) = next
         .checked_sub(1)
         .and_then(|last| layout.slots.get_mut(last))
      {
         last.tail = trailing;
      } else if let Some(only) = layout.slots.first_mut() {
         *only = Slot {
            dm:    NO_DM,
            first: u32::try_from(first).unwrap_or(0),
            lead:  trailing,
            tail:  0,
         };
      }
   }
   layout
}

unsafe fn channels(lists: &Lists, view: *mut u8, cx: usize) -> Option<&'static [u64]> {
   let (start, len) = unsafe { (lists.channels)(view, cx) };
   if start == 0 || !start.is_multiple_of(align_of::<u64>()) || len > MOST_CHANNELS {
      return None;
   }
   Some(unsafe { std::slice::from_raw_parts(ptr::with_exposed_provenance::<u64>(start), len) })
}

unsafe fn find_offset(
   lists: &Lists,
   view: *mut u8,
   owner: *mut u8,
   cx: usize,
   first: u64,
) -> Option<usize> {
   (0..MOST_TOP)
      .find_map(|index| {
         let (found, id) = unsafe { (lists.lookup)(view, owner, index, cx) };
         (found & 1 != 0).then_some((index, id))
      })
      .and_then(|(index, id)| (id == first).then_some(index))
}

fn current_plan() -> Option<Arc<DmLayout>> {
   PLAN.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

fn slot_for(
   lists: &Lists,
   [view, owner]: [*mut u8; 2],
   index: usize,
   cx: usize,
) -> Option<(Slot, usize, Option<u64>, Arc<DmLayout>)> {
   let ids = unsafe { channels(lists, view, cx) }?;
   let version = VERSION.now();
   CACHE.with_borrow_mut(|cache| {
      if cache.version != version || cache.ids.as_slice() != ids {
         cache.version = version;
         cache.ids.clear();
         cache.ids.extend_from_slice(ids);
         cache.plan = current_plan();
         cache.offset = match ids.first() {
            Some(&first) => unsafe { find_offset(lists, view, owner, cx, first) },
            None => None,
         };
         cache.layout = cache
            .plan
            .as_deref()
            .map_or_else(Layout::default, |plan| arrange(ids, plan));
         log::info!(
            "dm list: arranged {} DMs after {:?} top rows, {} headings",
            ids.len(),
            cache.offset,
            cache.layout.heads.len()
         );
      }
      let offset = cache.offset?;
      let slot = *cache.layout.slots.get(index.checked_sub(offset)?)?;
      let channel = cache.ids.get(slot.dm as usize).copied();
      Some((slot, offset, channel, Arc::clone(cache.plan.as_ref()?)))
   })
}

unsafe extern "C" fn row_detour(
   out: *mut RawElement,
   view: *mut u8,
   owner: *mut u8,
   index: usize,
   closure: *mut u8,
   window: *mut u8,
   cx: *const usize,
) -> *mut RawElement {
   let row = ROW.function();
   let theirs = |out, index| unsafe { row(out, view, owner, index, closure, window, cx) };
   let build = |index| {
      let mut built = MaybeUninit::<RawElement>::uninit();
      theirs(built.as_mut_ptr(), index);
      unsafe { built.assume_init() }
   };
   remember_view(window);
   let active = ACTIVE.load(Ordering::Acquire);
   let watch = WATCH.load(Ordering::Acquire);
   if !active && !watch || view.is_null() || cx.is_null() {
      return theirs(out, index);
   }
   let lists = LISTS.wait();
   if !active {
      let (found, channel) = unsafe { (lists.lookup)(view, owner, index, cx.read()) };
      if found & 1 == 0 {
         return theirs(out, index);
      }
      let mut built = Some(build(index));
      let wrapped = guarded(|| watched(&mut built, channel)).flatten();
      let written = unsafe { write_row(out, wrapped, built) };
      return if written { out } else { theirs(out, index) };
   }
   let found = guarded(|| slot_for(lists, [view, owner], index, unsafe { cx.read() }));
   let Some((slot, offset, channel, plan)) = found.flatten() else {
      return theirs(out, index);
   };
   let dm = (slot.dm != NO_DM).then(|| offset + slot.dm as usize);
   if slot.plain()
      && !watch
      && let Some(dm) = dm
   {
      return theirs(out, dm);
   }
   let mut built = dm.map(build);
   let channel = channel.filter(|_| watch);
   let drawn = guarded(|| {
      let drawn = compose(&plan, slot, &mut built, channel);
      if MENU_DRAWN.take() {
         let app = ptr::with_exposed_provenance_mut(unsafe { cx.read() });
         modal::register_escape("velacord-dm-menu", window.cast(), app);
      }
      drawn
   });
   let written = unsafe { write_row(out, drawn.flatten(), built) }
      || dm.is_none() && unsafe { write_row(out, bare_box(), None) };
   if written {
      out
   } else {
      theirs(out, dm.unwrap_or(index))
   }
}

unsafe fn write_row(
   out: *mut RawElement,
   drawn: Option<BareBox>,
   built: Option<RawElement>,
) -> bool {
   match (drawn, built) {
      (Some(column), _) => store_any(column, out),
      (None, Some(built)) => unsafe { ptr::write(out, built) },
      (None, None) => return false,
   }
   true
}

fn push_built(column: &mut BareBox, built: &mut Option<RawElement>) -> bool {
   let Some(mut element) = built.take() else {
      return false;
   };
   if append_any(column, &mut element) {
      return true;
   }
   *built = Some(element);
   false
}

fn watched(built: &mut Option<RawElement>, channel: u64) -> Option<BareBox> {
   let mut column = pile_up(0.0)?;
   if !push_built(&mut column, built) {
      return None;
   }
   modal::on_mouse_press(&mut column, channel as *mut u8, &DM_PRESS_VTBL);
   Some(column)
}

fn compose(
   plan: &DmLayout,
   slot: Slot,
   built: &mut Option<RawElement>,
   channel: Option<u64>,
) -> Option<BareBox> {
   let mut column = pile_up(0.0)?;
   let first = slot.first as usize;
   let lead = first + usize::from(slot.lead);
   let tail = lead + usize::from(slot.tail);
   for at in first..lead {
      column = push_heading(column, plan, at)?;
   }
   if built.is_some() {
      match channel {
         Some(channel) => {
            let row = watched(built, channel)?;
            column = append_box(column, row);
         },
         None => {
            if !push_built(&mut column, built) {
               return None;
            }
         },
      }
   }
   for at in lead..tail {
      column = match push_heading(column, plan, at) {
         Some(column) => column,
         None => return pile_up(0.0),
      };
   }
   Some(column)
}

fn push_heading(column: BareBox, plan: &DmLayout, at: usize) -> Option<BareBox> {
   let head = CACHE.with_borrow(|cache| cache.layout.heads.get(at).copied())?;
   if head == REST {
      return Some(append_box(column, rule()?));
   }
   let heading = plan.headings.get(usize::from(head))?;
   let column = append_box(column, heading_row(heading)?);
   if MENU.load(Ordering::Acquire) != heading.id {
      return Some(column);
   }
   let menu = heading_menu()?;
   MENU_DRAWN.set(true);
   Some(append_box(column, menu))
}

fn rule() -> Option<BareBox> {
   let line = bare_box()?.styled(|s| {
      s.size([share_done(1.0), gpui_px(RULE_PX)]);
      s.plain_ground(color_as_hsla(velacord_palette().border));
   });
   let around = [RULE_PAD_TOP, PAD_SIDE, PAD_BOTTOM, PAD_SIDE];
   Some(bare_box()?.styled(|s| s.pad_sides(around)).with(line))
}

fn heading_row(heading: &DmHeading) -> Option<BareBox> {
   let quiet = || color_as_hsla(velacord_palette().quiet_text);
   let color = heading.color.map_or_else(quiet, argb_as_hsla);
   let mut row = gpui::line_up(ROOM_BETWEEN, false)?.styled(|s| {
      s.pad_sides([PAD_TOP, PAD_SIDE, PAD_BOTTOM, PAD_SIDE]);
      s.pointer();
   });
   let arrow = if heading.collapsed {
      SHUT_ARROW
   } else {
      OPEN_ARROW
   };
   if let Some(mut arrow) = gpui::svg_as_any(arrow, gpui_px(ARROW_PX), color) {
      append_any(&mut row, &mut arrow);
   }
   let label = bare_box()?.styled(|s| {
      s.letters([FONT_HEIGHT, LINE_HEIGHT_PX], color);
      s.weight(Some(SEMIBOLD));
   });
   let mut row = row.with(label.holding(words_as_any(&heading.title)?)?);
   modal::on_mouse_press(&mut row, heading.id as *mut u8, &PRESS_TABLE);
   Some(row)
}

fn heading_menu() -> Option<BareBox> {
   let card = pile_up(0.0)?.styled(|s| {
      s.inset_both(0.0, MENU_INSET);
      s.round(MENU_RADIUS);
      s.plain_ground(color_as_hsla(velacord_palette().raised_back));
   });
   let card = card.with_all((0..MENU_ITEMS.len()).filter_map(entry_of_menu));
   let around = [MENU_INSET, PAD_SIDE, 0.0, PAD_SIDE];
   Some(bare_box()?.styled(|s| s.pad_sides(around)).with(card))
}

fn entry_of_menu(at: usize) -> Option<BareBox> {
   let palette = velacord_palette();
   let (id, label, action) = MENU_ITEMS[at];
   let color = if action == HeadingAction::Delete {
      palette.danger
   } else {
      palette.text
   };
   let mut item = gpui::line_up(0.0, false)?.styled(|s| {
      s.inset_both(MENU_PAD_X, MENU_PAD_Y);
      s.pointer();
      s.letters([MENU_FONT_PX, MENU_LINE_PX], color_as_hsla(color));
      s.weight(Some(MEDIUM));
   });
   gpui::ground_on_hover(&mut item, id, faded(color_as_hsla(palette.text), 0.06));
   let mut item = item.holding(words_as_any(label)?)?;
   modal::on_mouse_press(&mut item, at as *mut u8, &MENU_PRESS_VTBL);
   Some(item)
}

static PRESS_TABLE: ClosureTable = ClosureTable::zst(heading_press as *const c_void);
static MENU_PRESS_VTBL: ClosureTable = ClosureTable::zst(pressed_in_menu as *const c_void);
static DM_PRESS_VTBL: ClosureTable = ClosureTable::zst(dm_press as *const c_void);

fn pressed(
   event: *const c_void,
   phase: u8,
   hit_area: *const c_void,
   window: *const c_void,
) -> Option<MouseButton> {
   if phase != modal::BUBBLING || !modal::hovered(hit_area, window) {
      return None;
   }
   unsafe { modal::mouse_button(event) }
}

pub fn shut_menu() -> bool {
   let open = MENU.swap(NO_MENU, Ordering::AcqRel) != NO_MENU;
   if open {
      redraw();
   }
   open
}

unsafe fn heading_press(
   data: *const u8,
   event: *const c_void,
   phase: u8,
   hit_area: *const c_void,
   window: *const c_void,
   app: *mut u8,
) {
   let _ = panic::catch_unwind(|| {
      let id = data as u64;
      match pressed(event, phase, hit_area, window) {
         Some(MouseButton::Left) => {
            shut_menu();
            toggle(id);
         },
         Some(MouseButton::Right) if WATCH.load(Ordering::Acquire) => {
            if MENU.swap(id, Ordering::AcqRel) == id {
               MENU.store(NO_MENU, Ordering::Release);
            }
            redraw();
         },
         _ => return,
      }
      unsafe { modal::stop_propagation(app) };
   });
}

unsafe fn pressed_in_menu(
   data: *const u8,
   event: *const c_void,
   phase: u8,
   hit_area: *const c_void,
   window: *const c_void,
   app: *mut u8,
) {
   let _ = panic::catch_unwind(|| {
      if pressed(event, phase, hit_area, window) != Some(MouseButton::Left) {
         return;
      }
      let id = MENU.swap(NO_MENU, Ordering::AcqRel);
      if id == NO_MENU {
         return;
      }
      redraw();
      unsafe { modal::stop_propagation(app) };
      let Some(&(_, _, action)) = MENU_ITEMS.get(data as usize) else {
         return;
      };
      log::info!("dm list: {action:?} on heading {id}");
      send(DmEvent::Chosen { id, action });
   });
}

unsafe fn dm_press(
   data: *const u8,
   event: *const c_void,
   phase: u8,
   hit_area: *const c_void,
   window: *const c_void,
   _app: *mut u8,
) {
   let _ = panic::catch_unwind(|| {
      if phase != modal::CAPTURING || !modal::hovered(hit_area, window) {
         return;
      }
      shut_menu();
      if unsafe { modal::mouse_button(event) } == Some(MouseButton::Right) {
         *PICKED.lock().unwrap_or_else(PoisonError::into_inner) =
            Some((data as u64, Instant::now()));
         crate::context_menu::new_menu();
      }
   });
}

#[cfg(test)]
mod tests {
   use super::*;

   fn heading(id: u64, at: usize, collapsed: bool) -> DmHeading {
      DmHeading {
         id,
         at,
         title: format!("h{id}"),
         color: None,
         collapsed,
      }
   }

   fn head(head: u16) -> String {
      if head == REST {
         "--".to_owned()
      } else {
         format!("H{head}")
      }
   }

   fn shown(layout: &Layout) -> Vec<String> {
      let mut out = Vec::new();
      for slot in &layout.slots {
         let first = slot.first as usize;
         let lead = first + usize::from(slot.lead);
         let tail = lead + usize::from(slot.tail);
         out.extend(layout.heads[first..lead].iter().map(|at| head(*at)));
         if slot.dm != NO_DM {
            out.push(format!("{}", slot.dm));
         }
         out.extend(layout.heads[lead..tail].iter().map(|at| head(*at)));
      }
      out
   }

   fn plan(hidden: &[u64], order: &[u64], headings: Vec<DmHeading>) -> DmLayout {
      clean(DmLayout {
         hidden: hidden.to_vec(),
         order: order.to_vec(),
         headings,
      })
      .unwrap()
   }

   #[test]
   fn no_rules_keep_discords_order() {
      let ids = [10, 11, 12];
      let layout = arrange(&ids, &plan(&[], &[], Vec::new()));
      assert_eq!(shown(&layout), ["0", "1", "2"]);
      assert!(layout.slots.iter().all(|slot| slot.plain()));
   }

   #[test]
   fn hidden_dms_leave_empty_slots_at_the_end() {
      let ids = [10, 11, 12, 13];
      let layout = arrange(&ids, &plan(&[11, 99], &[], Vec::new()));
      assert_eq!(shown(&layout), ["0", "2", "3"]);
      assert_eq!(layout.slots.len(), 4);
      assert_eq!(layout.slots[3], Slot::EMPTY);
   }

   #[test]
   fn order_comes_first_and_skips_unknown_and_repeated_ids() {
      let ids = [10, 11, 12, 13];
      let layout = arrange(&ids, &plan(&[], &[13, 77, 11, 13], Vec::new()));
      assert_eq!(shown(&layout), ["3", "1", "0", "2"]);
   }

   #[test]
   fn headings_sit_above_their_dms_and_collapse_them() {
      let ids = [10, 11, 12, 13, 14];
      let layout = arrange(
         &ids,
         &plan(&[], &[12, 10, 14], vec![
            heading(1, 0, false),
            heading(2, 2, true),
            heading(3, 3, false),
         ]),
      );
      assert_eq!(shown(&layout), ["H0", "2", "0", "H1", "H2", "--", "1", "3"]);
      assert_eq!(layout.slots.len(), 5);
      assert_eq!(layout.slots[4], Slot::EMPTY);
   }

   #[test]
   fn trailing_headings_hang_below_the_last_dm() {
      let ids = [10, 11];
      let layout = arrange(
         &ids,
         &plan(&[], &[10, 11], vec![
            heading(1, 0, false),
            heading(2, 2, true),
         ]),
      );
      assert_eq!(shown(&layout), ["H0", "0", "1", "H1"]);
      assert_eq!(layout.slots[1].tail, 1);
   }

   #[test]
   fn a_heading_with_everything_collapsed_still_shows() {
      let ids = [10, 11];
      let layout = arrange(&ids, &plan(&[], &[10, 11], vec![heading(1, 0, true)]));
      assert_eq!(shown(&layout), ["H0"]);
      assert_eq!(layout.slots[0].dm, NO_DM);
      assert_eq!(layout.slots[1], Slot::EMPTY);
   }

   #[test]
   fn dms_outside_categories_stay_open_below_a_line() {
      let ids = [10, 11, 12];
      let layout = arrange(&ids, &plan(&[], &[11], vec![heading(1, 0, true)]));
      assert_eq!(shown(&layout), ["H0", "--", "0", "2"]);
   }

   #[test]
   fn hidden_wins_over_order() {
      let ids = [10, 11, 12];
      let layout = arrange(&ids, &plan(&[12], &[12, 11], vec![heading(5, 1, false)]));
      assert_eq!(shown(&layout), ["H0", "1", "--", "0"]);
   }

   #[test]
   fn no_dms_means_no_slots() {
      let layout = arrange(&[], &plan(&[], &[1], vec![heading(1, 0, false)]));
      assert!(layout.slots.is_empty());
   }

   #[test]
   fn plans_are_cleaned_and_capped() {
      let cleaned = plan(&[3, 1, 3], &[5, 5, 6], vec![
         DmHeading {
            title: format!("  a\nb{}  ", "x".repeat(100)),
            ..heading(1, 9, false)
         },
         heading(1, 0, false),
         heading(NO_MENU, 0, false),
      ]);
      assert_eq!(cleaned.hidden, [1, 3]);
      assert_eq!(cleaned.order, [5, 6]);
      assert_eq!(cleaned.headings.len(), 1);
      assert_eq!(cleaned.headings[0].at, 2);
      assert_eq!(cleaned.headings[0].title.chars().count(), MOST_TITLE_CHARS);
      let too_many = DmLayout {
         headings: (0..=MOST_HEADINGS as u64)
            .map(|id| heading(id, 0, false))
            .collect(),
         ..DmLayout::default()
      };
      assert_eq!(clean(too_many), Err(RuleError::TooMany));
   }
}
