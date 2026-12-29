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
   panic::{
      self,
      AssertUnwindSafe,
   },
   ptr,
   sync::{
      Arc,
      Mutex,
      OnceLock,
      PoisonError,
      atomic::{
         AtomicBool,
         AtomicU64,
         Ordering,
      },
      mpsc,
   },
   time::{
      Duration,
      Instant,
   },
};

use phoenix_hook::image::Image;
use phoenix_runtime::lists::{
   DmEvent,
   HeadingAction,
};
use phoenix_sigs::locate::dm_list::DmList;

use crate::{
   gpui::{
      self,
      ClosureTable,
      RawDiv,
      RawElement,
      argb_to_hsla,
      gpui_px,
      push_any,
      push_div,
      raw_div,
      share_done,
      str_to_any,
      style_div,
      v_stack,
      write_any,
   },
   mana_theme::{
      color_to_hsla,
      velacord_palette,
   },
   modal::{
      self,
      MouseButton,
   },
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
const FONT_PX: f32 = 12.0;
const LINE_PX: f32 = 16.0;
const ARROW_PX: f32 = 12.0;
const SEMIBOLD: f32 = 600.0;
const PAD_TOP: f32 = 16.0;
const PAD_BOTTOM: f32 = 4.0;
const PAD_SIDE: f32 = 8.0;
const GAP_PX: f32 = 4.0;
const ALIGN_CENTER: u8 = 4;
const CURSOR_POINTING_HAND: u8 = 5;
const MENU_FONT_PX: f32 = 13.0;
const MENU_LINE_PX: f32 = 18.0;
const MENU_PAD_Y: f32 = 6.0;
const MENU_PAD_X: f32 = 8.0;
const MENU_INSET: f32 = 4.0;
const MENU_RADIUS: f32 = 4.0;
const RULE_PX: f32 = 1.0;
const RULE_PAD_TOP: f32 = 12.0;
const MEDIUM: f32 = 500.0;
const MENU_ITEMS: [(&str, HeadingAction); 5] = [
   ("Rename", HeadingAction::Rename),
   ("Change color", HeadingAction::ChangeColor),
   ("Move up", HeadingAction::MoveUp),
   ("Move down", HeadingAction::MoveDown),
   ("Delete category", HeadingAction::Delete),
];
const OPEN_ARROW: &str = "icons/ChevronSmallDown.svg";
const SHUT_ARROW: &str = "icons/ChevronSmallRight.svg";

type RowFn = unsafe extern "C" fn(
   *mut RawElement,
   *mut u8,
   *mut u8,
   usize,
   *mut u8,
   *mut u8,
   *const usize,
) -> *mut RawElement;
type ChannelsFn = unsafe extern "Rust" fn(*mut u8, usize) -> (usize, usize);
type LookupFn = unsafe extern "Rust" fn(*mut u8, *mut u8, usize, usize) -> (u64, u64);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Heading {
   pub id:        u64,
   pub at:        usize,
   pub title:     String,
   pub color:     Option<u32>,
   pub collapsed: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plan {
   pub hidden:   Vec<u64>,
   pub order:    Vec<u64>,
   pub headings: Vec<Heading>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum PlanError {
   TooMany,
}

struct Hooks {
   row:      RowFn,
   lookup:   LookupFn,
   channels: ChannelsFn,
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
   plan:    Option<Arc<Plan>>,
   layout:  Layout,
}

static HOOKS: OnceLock<Hooks> = OnceLock::new();
static ACTIVE: AtomicBool = AtomicBool::new(false);
static VERSION: AtomicU64 = AtomicU64::new(1);
static PLAN: Mutex<Option<Arc<Plan>>> = Mutex::new(None);
static WATCH: AtomicBool = AtomicBool::new(false);
static MENU: AtomicU64 = AtomicU64::new(NO_MENU);
static PICKED: Mutex<Option<(u64, Instant)>> = Mutex::new(None);
static OPENED: AtomicU64 = AtomicU64::new(NO_MENU);

thread_local! {
   static CACHE: RefCell<Cache> = RefCell::new(Cache::default());
   static MENU_DRAWN: Cell<bool> = const { Cell::new(false) };
}

pub fn install(image: &Image<'static>, ix: &crate::located::LazyMap<'_>) {
   if !gpui::supports_push_any() {
      log::warn!("dm list: GPUI push primitives unavailable, the DM list stays as it is");
      return;
   }
   let found: DmList = match crate::located::DM_LIST.get(ix) {
      Ok(found) => found,
      Err(err) => {
         log::warn!("dm list: {err}, the DM list stays as it is");
         return;
      },
   };
   let Some(row) = (unsafe {
      crate::hook_sret::<RowFn>(
         image,
         found.row,
         row_detour as *const () as usize,
         "dm list rows",
      )
   }) else {
      return;
   };
   let hooks = unsafe {
      Hooks {
         row,
         lookup: std::mem::transmute::<usize, LookupFn>(found.lookup),
         channels: std::mem::transmute::<usize, ChannelsFn>(found.channels),
      }
   };
   if HOOKS.set(hooks).is_ok() {
      log::info!(
         "dm list: hooked the rows @ {:#x} (lookup {:#x}, channels {:#x})",
         found.row,
         found.lookup,
         found.channels
      );
   }
}

#[must_use]
pub fn hooked() -> bool {
   HOOKS.get().is_some()
}

fn clean(mut plan: Plan) -> Result<Plan, PlanError> {
   if plan.headings.len() > MOST_HEADINGS
      || plan.order.len() > MOST_ORDERED
      || plan.hidden.len() > MOST_HIDDEN
   {
      return Err(PlanError::TooMany);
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

pub fn set_plan(plan: Plan) -> Result<(), PlanError> {
   let plan = clean(plan)?;
   let empty = plan.hidden.is_empty() && plan.order.is_empty() && plan.headings.is_empty();
   let mut held = PLAN.lock().unwrap_or_else(PoisonError::into_inner);
   if held.as_deref() == Some(&plan) || held.is_none() && empty {
      return Ok(());
   }
   *held = (!empty).then(|| Arc::new(plan));
   ACTIVE.store(held.is_some(), Ordering::Release);
   VERSION.fetch_add(1, Ordering::AcqRel);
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
   crate::context_menu::thaw(None);
   static WORKER: OnceLock<Option<mpsc::Sender<DmEvent>>> = OnceLock::new();
   let worker = WORKER.get_or_init(|| {
      let (tx, rx) = mpsc::channel::<DmEvent>();
      let spawned = std::thread::Builder::new()
         .name("velacord-dm-list".to_owned())
         .spawn(move || {
            while let Ok(event) = rx.recv() {
               phoenix_runtime::wasm_dm_event(event);
            }
         });
      match spawned {
         Ok(_) => Some(tx),
         Err(err) => {
            log::warn!("dm list: no thread for heading events: {err}");
            None
         },
      }
   });
   if let Some(tx) = worker
      && tx.send(event).is_err()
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
   VERSION.fetch_add(1, Ordering::AcqRel);
   drop(held);
   send(DmEvent::Toggled { id, collapsed });
   log::info!(
      "dm list: heading {id} is now {}",
      if collapsed { "collapsed" } else { "open" }
   );
   redraw();
}

fn redraw() {
   crate::redraw::invalidate_or_fallback(&[crate::redraw::Target::DmList]);
   crate::redraw::kick();
}

fn remember_view(window: *mut u8) {
   thread_local! {
      static SEEN: Cell<Option<crate::redraw::EntityId>> = const { Cell::new(None) };
   }
   if let Some(view) = unsafe { crate::redraw::read_current_view(window.cast()) }
      && SEEN.replace(Some(view)) != Some(view)
   {
      crate::redraw::register(crate::redraw::Target::DmList, view);
   }
}

enum Item {
   Head(u16),
   Dm(u32),
}

fn arrange(ids: &[u64], plan: &Plan) -> Layout {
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

unsafe fn channels(hooks: &Hooks, view: *mut u8, cx: usize) -> Option<&'static [u64]> {
   let (start, len) = unsafe { (hooks.channels)(view, cx) };
   if start == 0 || !start.is_multiple_of(align_of::<u64>()) || len > MOST_CHANNELS {
      return None;
   }
   Some(unsafe { std::slice::from_raw_parts(ptr::with_exposed_provenance::<u64>(start), len) })
}

unsafe fn find_offset(
   hooks: &Hooks,
   view: *mut u8,
   owner: *mut u8,
   cx: usize,
   first: u64,
) -> Option<usize> {
   (0..MOST_TOP)
      .find_map(|index| {
         let (found, id) = unsafe { (hooks.lookup)(view, owner, index, cx) };
         (found & 1 != 0).then_some((index, id))
      })
      .and_then(|(index, id)| (id == first).then_some(index))
}

fn current_plan() -> Option<Arc<Plan>> {
   PLAN.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

fn slot_for(
   hooks: &Hooks,
   [view, owner]: [*mut u8; 2],
   index: usize,
   cx: usize,
) -> Option<(Slot, usize, Option<u64>, Arc<Plan>)> {
   let ids = unsafe { channels(hooks, view, cx) }?;
   let version = VERSION.load(Ordering::Acquire);
   CACHE.with_borrow_mut(|cache| {
      if cache.version != version || cache.ids.as_slice() != ids {
         cache.version = version;
         cache.ids.clear();
         cache.ids.extend_from_slice(ids);
         cache.plan = current_plan();
         cache.offset = match ids.first() {
            Some(&first) => unsafe { find_offset(hooks, view, owner, cx, first) },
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
   let hooks = HOOKS.wait();
   remember_view(window);
   let active = ACTIVE.load(Ordering::Acquire);
   let watch = WATCH.load(Ordering::Acquire);
   if !active && !watch || view.is_null() || cx.is_null() {
      return unsafe { (hooks.row)(out, view, owner, index, closure, window, cx) };
   }
   if !active {
      let (found, channel) = unsafe { (hooks.lookup)(view, owner, index, cx.read()) };
      if found & 1 == 0 {
         return unsafe { (hooks.row)(out, view, owner, index, closure, window, cx) };
      }
      let mut built = MaybeUninit::<RawElement>::uninit();
      let mut built = Some(unsafe {
         (hooks.row)(built.as_mut_ptr(), view, owner, index, closure, window, cx);
         built.assume_init()
      });
      let wrapped = panic::catch_unwind(AssertUnwindSafe(|| watched(&mut built, channel)));
      match (wrapped, built) {
         (Ok(Some(column)), _) => write_any(column, out),
         (_, Some(built)) => unsafe { ptr::write(out, built) },
         (_, None) => return unsafe { (hooks.row)(out, view, owner, index, closure, window, cx) },
      }
      return out;
   }
   let found = panic::catch_unwind(AssertUnwindSafe(|| {
      slot_for(hooks, [view, owner], index, unsafe { cx.read() })
   }));
   let Ok(Some((slot, offset, channel, plan))) = found else {
      return unsafe { (hooks.row)(out, view, owner, index, closure, window, cx) };
   };
   let dm = (slot.dm != NO_DM).then(|| offset + slot.dm as usize);
   if slot.plain()
      && !watch
      && let Some(dm) = dm
   {
      return unsafe { (hooks.row)(out, view, owner, dm, closure, window, cx) };
   }
   let mut built = dm.map(|dm| {
      let mut built = MaybeUninit::<RawElement>::uninit();
      unsafe {
         (hooks.row)(built.as_mut_ptr(), view, owner, dm, closure, window, cx);
         built.assume_init()
      }
   });
   let channel = channel.filter(|_| watch);
   let drawn = panic::catch_unwind(AssertUnwindSafe(|| {
      let drawn = compose(&plan, slot, &mut built, channel);
      if MENU_DRAWN.take() {
         let app = ptr::with_exposed_provenance_mut(unsafe { cx.read() });
         modal::register_escape("velacord-dm-menu", window.cast(), app);
      }
      drawn
   }));
   match (drawn, built) {
      (Ok(Some(column)), _) => write_any(column, out),
      (_, Some(built)) => unsafe { ptr::write(out, built) },
      (_, None) => {
         if dm.is_some() || !write_empty(out) {
            let row = dm.unwrap_or(index);
            return unsafe { (hooks.row)(out, view, owner, row, closure, window, cx) };
         }
      },
   }
   out
}

fn write_empty(out: *mut RawElement) -> bool {
   let Some(empty) = raw_div() else {
      return false;
   };
   write_any(empty, out);
   true
}

fn push_built(column: &mut RawDiv, built: &mut Option<RawElement>) -> bool {
   let Some(mut element) = built.take() else {
      return false;
   };
   if push_any(column, &mut element) {
      return true;
   }
   *built = Some(element);
   false
}

fn watched(built: &mut Option<RawElement>, channel: u64) -> Option<RawDiv> {
   let mut column = v_stack(0.0)?;
   if !push_built(&mut column, built) {
      return None;
   }
   modal::listen_mouse_down(&mut column, channel as *mut u8, &DM_PRESS_VTBL);
   Some(column)
}

fn compose(
   plan: &Plan,
   slot: Slot,
   built: &mut Option<RawElement>,
   channel: Option<u64>,
) -> Option<RawDiv> {
   let mut column = v_stack(0.0)?;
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
            column = push_div(column, row);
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
         None => return v_stack(0.0),
      };
   }
   Some(column)
}

fn push_heading(column: RawDiv, plan: &Plan, at: usize) -> Option<RawDiv> {
   let head = CACHE.with_borrow(|cache| cache.layout.heads.get(at).copied())?;
   if head == REST {
      return Some(push_div(column, rule()?));
   }
   let heading = plan.headings.get(usize::from(head))?;
   let column = push_div(column, heading_row(heading)?);
   if MENU.load(Ordering::Acquire) != heading.id {
      return Some(column);
   }
   let menu = heading_menu()?;
   MENU_DRAWN.set(true);
   Some(push_div(column, menu))
}

fn rule() -> Option<RawDiv> {
   let palette = velacord_palette();
   let mut wrap = raw_div()?;
   style_div(&mut wrap, |s| {
      s.length(s.at.padding[0], gpui_px(RULE_PAD_TOP));
      s.length(s.at.padding[2], gpui_px(PAD_BOTTOM));
      s.lengths(&[s.at.padding[1], s.at.padding[3]], gpui_px(PAD_SIDE));
   });
   let mut line = raw_div()?;
   style_div(&mut line, |s| {
      s.length(s.at.size[0], share_done(1.0));
      s.length(s.at.size[1], gpui_px(RULE_PX));
      s.solid_background(color_to_hsla(palette.border, None));
   });
   Some(push_div(wrap, line))
}
fn heading_row(heading: &Heading) -> Option<RawDiv> {
   let palette = velacord_palette();
   let color = heading
      .color
      .map_or_else(|| color_to_hsla(palette.quiet_text, None), argb_to_hsla);
   let mut row = gpui::h_row(GAP_PX, false)?;
   style_div(&mut row, |s| {
      s.length(s.at.padding[0], gpui_px(PAD_TOP));
      s.length(s.at.padding[2], gpui_px(PAD_BOTTOM));
      s.lengths(&[s.at.padding[1], s.at.padding[3]], gpui_px(PAD_SIDE));
      s.set(s.at.flex.align, ALIGN_CENTER);
      s.set(s.at.cursor, CURSOR_POINTING_HAND);
   });
   let arrow = if heading.collapsed {
      SHUT_ARROW
   } else {
      OPEN_ARROW
   };
   if let Some(mut arrow) = gpui::svg_any(arrow, gpui_px(ARROW_PX), color) {
      push_any(&mut row, &mut arrow);
   }
   let mut label = raw_div()?;
   style_div(&mut label, |s| {
      s.length(s.at.text.size, gpui_px(FONT_PX));
      s.length(s.at.text.line_height, gpui_px(LINE_PX));
      s.hsla(s.at.text.color, color);
      if let Some(field) = s.at.text.weight {
         s.float(field, SEMIBOLD);
      }
   });
   let mut text = str_to_any(&heading.title)?;
   if !push_any(&mut label, &mut text) {
      return None;
   }
   row = push_div(row, label);
   modal::listen_mouse_down(&mut row, heading.id as *mut u8, &PRESS_VTBL);
   Some(row)
}

fn heading_menu() -> Option<RawDiv> {
   let palette = velacord_palette();
   let mut wrap = raw_div()?;
   style_div(&mut wrap, |s| {
      s.length(s.at.padding[0], gpui_px(MENU_INSET));
      s.lengths(&[s.at.padding[1], s.at.padding[3]], gpui_px(PAD_SIDE));
   });
   let mut card = v_stack(0.0)?;
   style_div(&mut card, |s| {
      s.lengths(&[s.at.padding[0], s.at.padding[2]], gpui_px(MENU_INSET));
      s.lengths(&s.at.border.corners, gpui_px(MENU_RADIUS));
      s.solid_background(color_to_hsla(palette.raised_back, None));
   });
   for (at, (label, action)) in MENU_ITEMS.iter().enumerate() {
      let color = if *action == HeadingAction::Delete {
         palette.danger
      } else {
         palette.text
      };
      if let Some(item) = menu_item(label, at, color_to_hsla(color, None)) {
         card = push_div(card, item);
      }
   }
   Some(push_div(wrap, card))
}

fn menu_item(label: &str, at: usize, color: [f32; 4]) -> Option<RawDiv> {
   const IDS: [&str; 5] = [
      "velacord-dm-menu-0",
      "velacord-dm-menu-1",
      "velacord-dm-menu-2",
      "velacord-dm-menu-3",
      "velacord-dm-menu-4",
   ];
   let palette = velacord_palette();
   let mut item = gpui::h_row(0.0, false)?;
   style_div(&mut item, |s| {
      s.lengths(&[s.at.padding[0], s.at.padding[2]], gpui_px(MENU_PAD_Y));
      s.lengths(&[s.at.padding[1], s.at.padding[3]], gpui_px(MENU_PAD_X));
      s.set(s.at.flex.align, ALIGN_CENTER);
      s.set(s.at.cursor, CURSOR_POINTING_HAND);
      s.length(s.at.text.size, gpui_px(MENU_FONT_PX));
      s.length(s.at.text.line_height, gpui_px(MENU_LINE_PX));
      s.hsla(s.at.text.color, color);
      if let Some(field) = s.at.text.weight {
         s.float(field, MEDIUM);
      }
   });
   if let Some(id) = IDS.get(at) {
      gpui::hover_background(&mut item, id, color_to_hsla(palette.text, Some(0.06)));
   }
   let mut text = str_to_any(label)?;
   if !push_any(&mut item, &mut text) {
      return None;
   }
   modal::listen_mouse_down(&mut item, at as *mut u8, &MENU_PRESS_VTBL);
   Some(item)
}

type PressFn = unsafe fn(*const u8, *const c_void, u8, *const c_void, *const c_void, *mut u8);

static PRESS_VTBL: ClosureTable = listener(heading_press);
static MENU_PRESS_VTBL: ClosureTable = listener(menu_press);
static DM_PRESS_VTBL: ClosureTable = listener(dm_press);

const fn listener(call: PressFn) -> ClosureTable {
   ClosureTable {
      drop_in_place: keep_data as *const c_void,
      size:          0,
      align:         1,
      run_once:      call as *const c_void,
      run_again:     call as *const c_void,
      call:          call as *const c_void,
      extra:         ptr::null(),
   }
}

const unsafe extern "C" fn keep_data(_data: *mut u8) {}

fn pressed(
   event: *const c_void,
   phase: u8,
   hit_area: *const c_void,
   window: *const c_void,
) -> Option<MouseButton> {
   if phase != modal::PHASE_BUBBLE || !modal::hovered(hit_area, window) {
      return None;
   }
   unsafe { modal::mouse_button(event) }
}

pub fn close_menu() -> bool {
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
            close_menu();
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

unsafe fn menu_press(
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
      let Some(&(_, action)) = MENU_ITEMS.get(data as usize) else {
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
      if phase != modal::PHASE_CAPTURE || !modal::hovered(hit_area, window) {
         return;
      }
      close_menu();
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

   fn heading(id: u64, at: usize, collapsed: bool) -> Heading {
      Heading {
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

   fn plan(hidden: &[u64], order: &[u64], headings: Vec<Heading>) -> Plan {
      clean(Plan {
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
         Heading {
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
      let too_many = Plan {
         headings: (0..=MOST_HEADINGS as u64)
            .map(|id| heading(id, 0, false))
            .collect(),
         ..Plan::default()
      };
      assert_eq!(clean(too_many), Err(PlanError::TooMany));
   }
}
