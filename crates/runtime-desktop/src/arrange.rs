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
      atomic::{
         AtomicBool,
         AtomicU8,
         AtomicU32,
         AtomicUsize,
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
   Arrangement,
   Edge,
   Picture,
   ScreenPart,
   ScreenPlace,
   ServerBar,
   Surfaces,
};
use phoenix_sigs::locate::{
   body_layout::BodyLayout,
   side_panel::SidePanel,
};

use crate::{
   detour::Original,
   glass,
   gpui::{
      BareBox,
      FULL_WIDTH,
      RawElement,
      Style,
      append_any,
      argb_as_hsla,
      bare_box,
      box_as_any,
      chrome::faded,
      color_behind,
      dress_box,
      gpui_px,
      image_behind,
      image_over,
      image_within,
      share_done,
   },
   layout::{
      self,
      Rect,
      Scene,
      Solved,
      Usual,
   },
   located::{
      self,
      LazyMap,
      OrWarn as _,
   },
   switches::locked,
   window_theme::{
      card_mark,
      page_mark,
   },
};

const WHAT: &str = "arrange";
const PICTURE_PARTS: [(&[u8], ScreenPart); 5] = [
   (b"rail", ScreenPart::Servers),
   (b"sidebar-nav", ScreenPart::Channels),
   (PANEL, ScreenPart::Panel),
   (b"title-bar", ScreenPart::TitleBar),
   (b"composer-area", ScreenPart::MessageBox),
];

struct Seen {
   place: usize,
   part:  Part,
   style: *mut u8,
}

type RailCall = unsafe extern "C" fn() -> f32;
type DivNewCall = unsafe extern "C" fn(*mut BareBox, *const c_void) -> *mut BareBox;
type RowCall = unsafe extern "C" fn(*mut u8, *const c_void, *const c_void) -> *mut u8;

const IN_ROW: u8 = 0;
const AUTO: u64 = 0xFFFF_FFFF;
const ROW_REVERSE: u8 = 2;
const COLUMN: u8 = 1;
const COLUMN_REVERSE: u8 = 3;
const AT_BOTTOM: u8 = 1;
const AT_TOP: u8 = 2;
const ICON_SIDE_PX: f32 = 40.0;
const FOLDER_ROUND: f32 = 16.0;
const BAR_PARTS: u8 = 2;
const SCROLLBAR_PX: f32 = 24.0;
const ROOMY_PX: f32 = 24000.0;
const TILE_PX: f32 = 72.0;
const AROUND_FOLDER: f32 = 8.0;
const CENTERED_ITEMS: u8 = 4;
const FOLDER_PX: f32 = 48.0;
const ICON_LABEL: usize = 0xc0;
const ICON_TILE: usize = 0x150;
const ICON_SHAPE: usize = 0x1a4;
const BUTTON_ICONS: [&[u8]; 3] = [
   b"icons/Clyde.svg",
   b"icons/CirclePlus.svg",
   b"icons/Compass.svg",
];
const SQUARE: u8 = 0;
const CIRCLE: u8 = 1;
const RAIL_SHAPE: [u8; 4] = [16, 20, 4, 0];
const AROUND_ICON: f32 = 32.0;
const ICONS_LEAST: f32 = 0.6;
const ICONS_MOST: f32 = 2.0;
const SPACING_MOST: f32 = 60.0;
const TILE_SOURCE: &[u8] = b"native.rs";
const LIST_FROM: &[u8] = b"rail.rs";
const GRAB_FROM: &[u8] = b"tile_view.rs";
const SCROLLER_SOURCE: &[u8] = b"scroller.rs";
const FOLDER_SOURCE: &[u8] = b"items.rs";
const CLIPS_OVERFLOW: u8 = 1;
const LONGEST_PATH: usize = 400;
const JUMP_MARK: &[u8] = b"rail_unread.rs";
const ABSOLUTE: u8 = 1;
pub const ELEMENT: u32 = 0;
pub const CHILD: usize = 0x20;
const MOST_CHILDREN: usize = 32;
const WORKSPACE: &[u8] = b"workspace";
const PANEL: &[u8] = b"user-panels-host";
const HEADER_DROP: f32 = 8.0;
const NARROWER: f32 = 4.0;
const HEAD_TOOLS: &[u8] = b"toolbar.rs";
const HEAD_SEARCH: &[u8] = b"search.rs";
const TOOLS_INSIDE: f32 = 14.0;
const INSIDE_CORNERS: f32 = 6.0;
const USUAL_SEARCH: f32 = 244.0;
const FREE_CORNER: f32 = 12.0;
const SIDE_PANELS: &[u8] = b"side-panel-";
const ABOVE_FIELD: f32 = 24.0;
const PANEL_MARGIN: f32 = 8.0;
const PANEL_ROUND: f32 = 8.0;
const USUAL_PANEL_HEIGHT: f32 = 90.0;
const MOST_PANEL_HEIGHT: f32 = 700.0;
pub const HEADER_HEIGHT: f32 = 50.0;
#[cfg(windows)]
const LIVE_REACH: f32 = 400.0;
const SAME_FRAME: Duration = Duration::from_micros(1500);
const SOLID: u32 = 0xFF00_0000;
const MEMBERS_WIDTH: f32 = 264.0;
const DIVIDER_WIDTH: f32 = 4.0;
const SMALLEST_WINDOW: f32 = 300.0;
const BLOCKS_MOUSE: u64 = 1;
const MOST_GAP: f32 = 24.0;
const MOST_ROUND: f32 = 40.0;
const PAGE_SOURCES: [&[u8]; 2] = [b"page.rs", b"chat_column.rs"];
const NOT_LAID: u8 = 0;
const LAID_TALL: u8 = 1;
const LAID_FLAT: u8 = 2;
const DROP_LINE: f32 = 4.0;
const VISIBLE: u8 = 0;
const OUTSIDE: f32 = -10_000.0;
const USUAL_MESSAGE: f32 = 66.0;
const USUAL_TITLE: f32 = 32.0;
const USUAL_MEMBERS: f32 = 265.0;
const UNSET: u64 = 0xFFFF_FFFE;

thread_local! {
   static CLIPS: RefCell<Vec<(*mut u8, bool)>> = const { RefCell::new(Vec::new()) };
   static MEMBERS_DRAWN: Cell<bool> = const { Cell::new(false) };
   static MEMBERS_STYLE: Cell<Option<*mut u8>> = const { Cell::new(None) };
   static PAGE_IS_UP: Cell<bool> = const { Cell::new(false) };
   static MEMBERS_OUT: Cell<bool> = const { Cell::new(false) };
   static APPLIED: Cell<Option<[f32; 2]>> = const { Cell::new(None) };
   static ZONE_PARTS: RefCell<Option<Vec<*mut u8>>> = const { RefCell::new(None) };
   static DRAWING_BAR: Cell<bool> = const { Cell::new(false) };
   static SPARE: RefCell<Vec<Seen>> = const { RefCell::new(Vec::new()) };
   static WATCHED: RefCell<Option<Vec<Seen>>> = const { RefCell::new(None) };
   static SIZES: RefCell<Vec<(usize, [f32; 2])>> = const { RefCell::new(Vec::new()) };
   static BAR_PART: Cell<u8> = const { Cell::new(0) };
   static AFTER_TILE: Cell<bool> = const { Cell::new(false) };
   static HEAD: Cell<Option<bool>> = const { Cell::new(None) };
   static IN_THREAD: Cell<bool> = const { Cell::new(false) };
   static BESIDE: Cell<Beside> = const { Cell::new(Beside::Nothing) };
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Beside {
   Nothing,
   Members,
   Thread,
   Search,
   Profile,
   ModView,
}

impl Beside {
   fn named(name: &[u8]) -> Option<Self> {
      Some(match name {
         b"members" => Self::Members,
         b"thread" => Self::Thread,
         b"search" => Self::Search,
         b"dm-profile" => Self::Profile,
         b"mod-view" => Self::ModView,
         _ => return None,
      })
   }

   const fn past_members(self) -> f32 {
      match self {
         Self::Search => 155.0,
         Self::Profile => 56.0,
         Self::Nothing | Self::Members | Self::Thread | Self::ModView => 0.0,
      }
   }
}

type PageCall =
   unsafe extern "C" fn(*mut u8, usize, usize, usize, usize, usize, usize, usize) -> *mut u8;

static PAGE: Original<PageCall> = Original::new();
static ROW: Original<RowCall> = Original::new();
static PICTURE: Mutex<Option<Picture>> = Mutex::new(None);
static RAIL: Original<RailCall> = Original::new();
static FOUND: OnceLock<BodyLayout> = OnceLock::new();
static DIV_NEW: Original<DivNewCall> = Original::new();
static SIDE: OnceLock<SidePanel> = OnceLock::new();
static MEMBERS_LEFT: AtomicBool = AtomicBool::new(false);
static SERVERS_RIGHT: AtomicBool = AtomicBool::new(false);
static BAR: Mutex<Option<ServerBar>> = Mutex::new(None);
static FLAT: AtomicU8 = AtomicU8::new(0);
static ICONS: AtomicU32 = AtomicU32::new(1.0_f32.to_bits());
static SPACING: AtomicU32 = AtomicU32::new(0);
static LAID: AtomicU8 = AtomicU8::new(NOT_LAID);
static OWN: AtomicBool = AtomicBool::new(false);
static ROUND: AtomicBool = AtomicBool::new(false);
static CHANNELS_RIGHT: AtomicBool = AtomicBool::new(false);
static PANEL_ON_TOP: AtomicBool = AtomicBool::new(false);
static HEIGHT_OF_PANEL: AtomicU32 = AtomicU32::new(USUAL_PANEL_HEIGHT.to_bits());
static ROOM_AROUND_PAGE: AtomicU32 = AtomicU32::new(0);
static PANEL_SEEN: AtomicU32 = AtomicU32::new(0);
static WINDOW_WIDTH: AtomicU32 = AtomicU32::new(0);
static HEIGHT_OF_WINDOW: AtomicU32 = AtomicU32::new(0);
static BODY_HEIGHT: AtomicU32 = AtomicU32::new(0);
static SURFACES: Mutex<Option<Surfaces>> = Mutex::new(None);

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
   install_bars(image, ix);
   let members = located::SIDE_PANEL.get(ix);
   if let Some(found) = members.or_warn(WHAT, "the member list stays where Discord puts it") {
      SIDE.get_or_init(|| found);
      unsafe { DIV_NEW.at_builder(image, found.div_new, div_detour, "arrange members") };
   }
   let icons = located::BLOB_MASK.get(ix);
   if let Some(found) = icons.or_warn(WHAT, "server icons keep their size and shape") {
      ICON_BYTES.get_or_init(|| found.size);
      unsafe { ICON_BUILD.at_builder(image, found.build, icon_detour, "shape of server icons") };
   }
   let zone = located::RAIL_ZONE.get(ix);
   if let Some(zone) = zone.or_warn(WHAT, "servers are dropped above and below an icon") {
      unsafe { ZONE.at_builder(image, zone, zone_detour, "server list drop zones") };
   }
   #[cfg(all(windows, x86_desktop))]
   tips::install(image, ix);
   let page = located::PAGE.get(ix);
   if let Some(page) = page.or_warn(WHAT, "the member list can't leave the chat") {
      unsafe { PAGE.at_builder(image, page, page_detour, "arrange page") };
   }
}

#[expect(clippy::too_many_arguments, reason = "the page takes eight")]
unsafe extern "C" fn page_detour(
   out: *mut u8,
   a1: usize,
   a2: usize,
   a3: usize,
   a4: usize,
   a5: usize,
   a6: usize,
   a7: usize,
) -> *mut u8 {
   if !layout::used() {
      BESIDE.set(Beside::Nothing);
      PAGE_IS_UP.set(room_around_page() > 0.0);
      let built = unsafe { PAGE.function()(out, a1, a2, a3, a4, a5, a6, a7) };
      PAGE_IS_UP.set(false);
      return built;
   }
   CLIPS.with_borrow_mut(Vec::clear);
   MEMBERS_OUT.set(members_out());
   MEMBERS_DRAWN.set(false);
   MEMBERS_STYLE.set(None);
   PAGE_IS_UP.set(true);
   let built = unsafe { PAGE.function()(out, a1, a2, a3, a4, a5, a6, a7) };
   PAGE_IS_UP.set(false);
   MEMBERS_OUT.set(false);
   let clips = CLIPS.take();
   if members_out() {
      for (style, emptied) in clips
         .into_iter()
         .filter_map(|(at, emptied)| Some((Style::over(at)?, emptied)))
      {
         if emptied {
            put(&style, Some(Rect::default()), [0.0; 2]);
         }
         style.set(style.at.overflow.x, VISIBLE);
         style.set(style.at.overflow.y, VISIBLE);
      }
      if let (Some(style), Some(solved)) =
         (MEMBERS_STYLE.take().and_then(Style::over), layout::solved())
      {
         let rect = solved.rect(ScreenPart::Members);
         let origin = members_origin(&solved);
         APPLIED.set(rect.map(|rect| [rect.left - origin[0], rect.top - origin[1]]));
         put(&style, rect, origin);
      }
   }
   layout::set_members(MEMBERS_DRAWN.get());
   built
}

fn members_out() -> bool {
   PAGE.is_hooked() && layout::solved().is_some() && layout::is_moved(ScreenPart::Members)
}

unsafe extern "C" fn div_detour(out: *mut BareBox, place: *const c_void) -> *mut BareBox {
   let built = unsafe { DIV_NEW.function()(out, place) };
   if !built.is_null() && !place.is_null() {
      if let Some(before_tools) = HEAD.get() {
         dress_head(unsafe { &mut *built }, source_of(place), before_tools);
      }
      size_part(unsafe { &mut *built }, place);
      #[cfg(all(windows, x86_desktop))]
      crate::folders::part_of_rail(unsafe { &mut *built });
      ZONE_PARTS.with_borrow_mut(|parts| {
         if let Some(parts) = parts {
            dress_box(unsafe { &mut *built }, |style| parts.push(style.start()));
         }
      });
      if PAGE_IS_UP.get()
         && source_of(place).ends_with(PAGE_SOURCES[0])
         && shows_page(source_of(place))
      {
         PAGE_IS_UP.set(false);
         if layout::used() {
            shape(unsafe { &mut *built }, ScreenPart::Chat);
         } else {
            dress_box(unsafe { &mut *built }, |style| {
               style.lengths(&style.at.padding, gpui_px(room_around_page()));
            });
         }
      }
      if MEMBERS_OUT.get() && shows_page(source_of(place)) {
         dress_box(unsafe { &mut *built }, |style| {
            CLIPS.with_borrow_mut(|clips| clips.push((style.start(), false)))
         });
      }
   }
   if DRAWING_BAR.get() && !watching() && !built.is_null() {
      shape_list(unsafe { &mut *built }, place);
   }
   if own_bar() && is_jump_mark(place) && !built.is_null() {
      dress_box(unsafe { &mut *built }, |style| {
         style.lengths(&style.at.max_size, gpui_px(0.0));
         style.set(style.at.overflow.x, CLIPS_OVERFLOW);
         style.set(style.at.overflow.y, CLIPS_OVERFLOW);
         style.float(style.at.opacity, 0.0);
      });
   }
   let Some(side) = SIDE.get() else {
      return built;
   };
   if built.is_null() || (place.addr() != side.row && place.addr() != side.panel) {
      return built;
   }
   if place.addr() == side.panel && layout::used() && MEMBERS_DRAWN.get() {
      let built = unsafe { &mut *built };
      layout::watch_part(built, ScreenPart::Members);
      shape(built, ScreenPart::Members);
      if members_out() {
         dress_box(built, |style| MEMBERS_STYLE.set(Some(style.start())));
      }
   }
   let left = MEMBERS_LEFT.load(Ordering::Relaxed);
   let gap = half_gap();
   dress_box(unsafe { &mut *built }, |style| {
      if place.addr() == side.panel {
         if left {
            style.length(style.at.inset[3], gpui_px(0.0));
         }
         if gap > 0.0 && BESIDE.get() == Beside::Members {
            style.lengths(&style.at.padding, gpui_px(gap));
         }
      } else if left {
         style.set(style.at.flex.direction, ROW_REVERSE);
      }
   });
   built
}

type ZoneCall = unsafe extern "C" fn(*mut u8, usize, u32, usize, f32, f32, usize, usize) -> *mut u8;

static ZONE: Original<ZoneCall> = Original::new();

#[expect(clippy::too_many_arguments, reason = "a drop zone takes eight")]
unsafe extern "C" fn zone_detour(
   out: *mut u8,
   rail: usize,
   side: u32,
   target: usize,
   top: f32,
   tall: f32,
   click: usize,
   cx: usize,
) -> *mut u8 {
   #[cfg(all(windows, x86_desktop))]
   let tall = if crate::folders::takes_no_drops(side) {
      0.0
   } else {
      tall
   };
   let outer = ZONE_PARTS.replace(own_bar().then(Vec::new));
   let built = unsafe { ZONE.function()(out, rail, side, target, top, tall, click, cx) };
   if let Some(parts) = ZONE_PARTS.replace(outer) {
      let mut parts = parts.into_iter().filter_map(Style::over);
      if let Some(zone) = parts.next() {
         let start = shape_zone(&zone, top, tall);
         for mark in parts {
            if top < 0.0
               && px_of(mark.read_length(mark.at.size[1]))
                  .is_some_and(|thick| thick < ICON_SIDE_PX / 4.0)
            {
               let middle = -spacing() / 2.0 - DROP_LINE / 2.0;
               mark.length(mark.at.inset[0], gpui_px((middle - start).max(0.0)));
            }
            if flat() {
               turn_mark(&mark);
            }
         }
      }
   }
   built
}

fn shape_zone(zone: &Style, top: f32, tall: f32) -> f32 {
   let icon = (ICON_SIDE_PX * icons()).round();
   let gap = spacing();
   let usual = ServerBar::default().spacing;
   let edge = |at: f32| {
      if at < 0.0 {
         at * ((gap + usual) / (2.0 * usual)).max(0.5)
      } else if at > ICON_SIDE_PX {
         icon + (at - ICON_SIDE_PX) * gap / usual
      } else {
         at * icon / ICON_SIDE_PX
      }
   };
   let [from, to] = [edge(top), edge(top + tall)].map(f32::round);
   let [up, _, _, left] = zone.at.inset;
   if flat() {
      zone.length(left, gpui_px(from + gap / 2.0));
      zone.length(up, gpui_px(0.0));
      zone.length(zone.at.size[0], gpui_px(to - from));
      zone.length(zone.at.size[1], gpui_px(icon));
   } else {
      zone.length(up, gpui_px(from));
      zone.length(zone.at.size[0], gpui_px(bar_height()));
      zone.length(zone.at.size[1], gpui_px(to - from));
   }
   from
}

fn turn_mark(mark: &Style) {
   let [up, right, bottom, left] = mark.at.inset;
   let [top, side, below, start] = [up, right, bottom, left].map(|at| mark.read_length(at));
   for (at, length) in [(left, top), (bottom, side), (right, below), (up, start)] {
      mark.length(at, length);
   }
   let [wide, tall] = mark.at.size.map(|at| mark.read_length(at));
   mark.length(mark.at.size[0], tall);
   mark.length(mark.at.size[1], wide);
}

fn shape_list(div: &mut BareBox, place: *const c_void) {
   let file = source_of(place);
   let wide = gpui_px(bar_wide() + SCROLLBAR_PX);
   if flat() && file.ends_with(SCROLLER_SOURCE) {
      dress_box(div, |style| style.length(style.at.min_size[0], wide));
   }
   if !file.ends_with(LIST_FROM) {
      return;
   }
   let part = BAR_PART.replace(BAR_PART.get() + 1);
   if part == 0 {
      crate::server_list::track_end(div);
   }
   dress_box(div, |style| {
      if part == 0 && flat() {
         style.lengths(&style.at.max_size, gpui_px(0.0));
         style.float(style.at.opacity, 0.0);
         return;
      }
      if part >= BAR_PARTS {
         style.lengths(&style.at.max_size, gpui_px(0.0));
      } else if part > 0 {
         style.length(style.at.min_size[1], gpui_px(ROOMY_PX));
      }
      if part < BAR_PARTS && flat() {
         style.length(style.at.min_size[0], wide);
      }
   });
}

fn shows_page(file: &[u8]) -> bool {
   PAGE_SOURCES.iter().any(|name| {
      file.ends_with(name)
         && matches!(
            file.len().checked_sub(name.len() + 1).map(|at| file[at]),
            Some(b'/' | b'\\')
         )
   })
}

fn is_jump_mark(place: *const c_void) -> bool {
   static KNOWN: AtomicUsize = AtomicUsize::new(0);
   if !DRAWING_BAR.get() || place.is_null() {
      return false;
   }
   if KNOWN.load(Ordering::Relaxed) == place.addr() {
      return true;
   }
   let found = source_of(place).ends_with(JUMP_MARK);
   if found {
      KNOWN.store(place.addr(), Ordering::Relaxed);
   }
   found
}

fn fit(div: &mut BareBox, id: &[u8]) {
   match id {
      b"rail" => layout::watch_part(div, ScreenPart::Servers),
      b"channels" => layout::watch_part(div, ScreenPart::Channels),
      b"chat-pane" => layout::watch_part(div, ScreenPart::Chat),
      b"friends-main" | b"forum-page" => {
         layout::watch_part(div, ScreenPart::Chat);
         layout::forget(ScreenPart::MessageBox);
      },
      PANEL => layout::watch_part(div, ScreenPart::Panel),
      b"title-bar" => layout::watch_part(div, ScreenPart::TitleBar),
      b"composer-area" => layout::watch_part(div, ScreenPart::MessageBox),
      b"side-panel-members" => {
         MEMBERS_DRAWN.set(true);
         if members_out() {
            dress_box(div, |style| {
               CLIPS.with_borrow_mut(|clips| clips.push((style.start(), true)))
            });
         }
      },
      b"app-body" => layout::watch_body(div),
      WORKSPACE => layout::watch_window(div),
      _ => {},
   }
   if let Some(solved) = layout::solved() {
      place_part(div, id, &solved);
   }
   if let Some((_, part)) = PICTURE_PARTS.iter().find(|(name, _)| *name == id) {
      shape(div, *part);
   }
}

pub fn dress(div: &mut BareBox, id: &[u8]) {
   if id == WORKSPACE && layout::active() {
      layout::follow_window(live_window());
   }
   if layout::used() {
      fit(div, id);
   }
   if id == WORKSPACE {
      dress_window(div);
      return;
   }
   if flat() && (id == b"rail" || id == b"rail-nav") {
      dress_box(div, |style| {
         style.length(style.at.min_size[0], crate::gpui::FULL_WIDTH)
      });
      return;
   }
   if id == b"rail-nav" {
      dress_rail(div);
      return;
   }
   if id == b"sidebar-nav" && holds_glass() {
      let [drop, narrower] = if has_panes() {
         [HEADER_DROP, NARROWER]
      } else {
         [0.0; 2]
      };
      dress_box(div, |style| {
         let [top, right, _, left] = style.at.padding;
         style.lengths(&[right, left], gpui_px(half_gap() + narrower));
         style.length(top, gpui_px(drop));
      });
      return;
   }
   if id == b"chat-pane" || id == WORKSPACE {
      HEAD.set(None);
   }
   if id == b"composer-area" && has_panes() {
      dress_box(div, |style| {
         let [top, ..] = style.at.padding;
         style.length(top, gpui_px(ABOVE_FIELD));
      });
   }
   if let Some(beside) = id.strip_prefix(SIDE_PANELS).and_then(Beside::named) {
      if beside != Beside::ModView {
         BESIDE.set(beside);
      }
      if half_gap() > 0.0 {
         dress_box(div, |style| {
            let [top, right, bottom, _] = style.at.padding;
            match beside {
               Beside::Search | Beside::Profile => {
                  style.lengths(&[top, right, bottom], gpui_px(half_gap()));
               },
               Beside::ModView if has_panes() => {
                  style.length(style.at.margin[1], gpui_px(half_gap()));
               },
               _ => {},
            }
         });
      }
   }
   if id == b"mod-view" && has_panes() {
      let body = f32::from_bits(BODY_HEIGHT.load(Ordering::Acquire));
      dress_box(div, |style| {
         style.length(style.at.margin[0], gpui_px(half_gap()));
         style.length(style.at.inset[1], gpui_px(half_gap()));
         if body > SMALLEST_WINDOW {
            let tall = 2.0f32.mul_add(-half_gap(), body);
            style.length(style.at.max_size[1], gpui_px(tall));
         }
      });
      return;
   }
   if id == b"thread-header" && has_panes() {
      dress_box(div, |style| {
         let [_, right, _, left] = style.at.margin;
         style.length(style.at.inset[0], gpui_px(HEADER_DROP));
         style.length(right, gpui_px(INSIDE_CORNERS));
         style.length(left, gpui_px(INSIDE_CORNERS - half_gap()));
      });
      return;
   }
   if id == b"thread-pane" && half_gap() > 0.0 {
      IN_THREAD.set(true);
      dress_box(div, |style| {
         style.length(style.at.padding[2], gpui_px(2.0 * half_gap()));
      });
   }
   if id == b"channel-header" {
      IN_THREAD.set(false);
   }
   if id == b"channel-header" && has_panes() {
      HEAD.set(Some(true));
      dress_box(div, |style| {
         let [_, _, _, left] = style.at.margin;
         style.length(style.at.inset[0], gpui_px(HEADER_DROP));
         style.length(left, gpui_px(NARROWER));
      });
      return;
   }
   if id != PANEL {
      paint(div, id);
      free_a_slot(div, id);
      return;
   }
   glass::lay_on(
      div,
      [0.0; 4],
      surfaces().map_or(PANEL_ROUND, |surfaces| limited(surfaces.round, MOST_ROUND)),
   );
   if layout::solved().is_some() {
      return;
   }
   let room = width_of_panel();
   if apart() && room > 0.0 {
      dress_box(div, |style| {
         style.length(style.at.max_size[0], gpui_px(room))
      });
   } else if second_bar() > 0.0 && room > 0.0 {
      dress_box(div, |style| {
         style.lengths(
            &[style.at.size[0], style.at.min_size[0], style.at.max_size[0]],
            gpui_px(room),
         );
      });
   }
}

#[cfg(all(windows, x86_desktop))]
fn second_bar() -> f32 {
   crate::folders::room()
}

#[cfg(not(all(windows, x86_desktop)))]
const fn second_bar() -> f32 {
   0.0
}

fn usual_rail() -> Option<f32> {
   RAIL.known().map(|rail| unsafe { rail() })
}

pub fn rail_wide() -> f32 {
   usual_rail().unwrap_or(0.0)
}

#[cfg(all(windows, x86_desktop))]
fn under_list() -> f32 {
   let gap = half_gap();
   if gap > 0.0 {
      2.0_f32.mul_add(gap, past_panel())
   } else {
      0.0
   }
}

pub fn window_width() -> f32 {
   if let Some(bar) = layout::solved().and_then(|solved| solved.rect(ScreenPart::Servers)) {
      return bar.wide;
   }
   f32::from_bits(WINDOW_WIDTH.load(Ordering::Acquire))
}

unsafe extern "C" fn rail_detour() -> f32 {
   let wide = window_width();
   if DRAWING_BAR.get() && flat() && wide > 0.0 {
      return wide;
   }
   if scaled() && !flat() {
      return bar_height();
   }
   unsafe { RAIL.function()() }
}

pub fn own_bar() -> bool {
   OWN.load(Ordering::Acquire) || flat()
}

pub fn bar_wide() -> f32 {
   if flat() { window_width() } else { bar_height() }
}

pub fn draw_bar<T>(draw: impl FnOnce() -> T) -> T {
   let outer = DRAWING_BAR.replace(own_bar());
   BAR_PART.set(0);
   let drawn = draw();
   DRAWING_BAR.set(outer);
   drawn
}

pub fn folder_corners() -> f32 {
   let corners = if ROUND.load(Ordering::Acquire) {
      FOLDER_PX / 2.0
   } else {
      FOLDER_ROUND
   };
   corners * icons()
}

pub fn icons() -> f32 {
   f32::from_bits(ICONS.load(Ordering::Acquire))
}

pub fn bar_height() -> f32 {
   if let Some(bar) = layout::solved().and_then(|solved| solved.rect(ScreenPart::Servers))
      && bar.wide > bar.tall
   {
      return bar.tall;
   }
   usual_bar_px()
}

fn usual_bar_px() -> f32 {
   ICON_SIDE_PX.mul_add(icons(), AROUND_ICON).round()
}

pub fn server_bar() -> ServerBar {
   locked(&BAR).unwrap_or_default()
}

pub fn bar_place() -> Edge {
   let Some(bar) = layout::solved().and_then(|solved| solved.rect(ScreenPart::Servers)) else {
      return server_bar().place;
   };
   let window = layout::size_of_window();
   let middle = [bar.left + bar.wide / 2.0, bar.top + bar.tall / 2.0];
   match (
      bar.wide > bar.tall,
      middle[0] > window[0] / 2.0,
      middle[1] > window[1] / 2.0,
   ) {
      (true, _, true) => Edge::Bottom,
      (true, _, false) => Edge::Top,
      (false, true, _) => Edge::Right,
      (false, false, _) => Edge::Left,
   }
}

pub fn set_server_bar(bar: &ServerBar) -> bool {
   let bar = ServerBar {
      icons: if bar.icons.is_finite() {
         bar.icons.clamp(ICONS_LEAST, ICONS_MOST)
      } else {
         1.0
      },
      spacing: limited(bar.spacing, SPACING_MOST),
      ..*bar
   };
   let sideways = matches!(bar.place, Edge::Top | Edge::Bottom);
   if sideways && !crate::server_list::filters() {
      return false;
   }
   let before = locked(&BAR).replace(bar);
   if before == Some(bar) {
      return true;
   }
   FLAT.store(
      match bar.place {
         Edge::Bottom => AT_BOTTOM,
         Edge::Top => AT_TOP,
         Edge::Left | Edge::Right => 0,
      },
      Ordering::Release,
   );
   ROUND.store(bar.round, Ordering::Release);
   let plain = ServerBar {
      round: bar.round,
      search: bar.search,
      ..ServerBar::default()
   };
   let own = sideways || bar != plain && crate::server_list::measures();
   let icons = if own && ICON_BUILD.is_hooked() {
      bar.icons
   } else {
      1.0
   };
   SPACING.store(
      (bar.spacing - ServerBar::default().spacing).to_bits(),
      Ordering::Release,
   );
   OWN.store(own, Ordering::Release);
   ICONS.store(icons.to_bits(), Ordering::Release);
   if !sideways {
      SERVERS_RIGHT.store(bar.place == Edge::Right, Ordering::Release);
   }
   crate::server_list::refilter();
   crate::accessories::redraw_all_windows();
   true
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
   Tile,
   List,
   Folder,
   Other,
}

#[derive(Clone, Copy, Debug)]
pub struct Entry {
   pub height: Option<f32>,
   pub line:   bool,
   pub folder: bool,
}

fn watching() -> bool {
   WATCHED.with_borrow(Option::is_some)
}

pub fn watch_entry<T>(draw: impl FnOnce() -> T) -> (T, Entry) {
   let outer = WATCHED.replace(Some(SPARE.take()));
   let drawn = draw();
   let mut seen = WATCHED.replace(outer).unwrap_or_default();
   let line = seen.iter().all(|seen| seen.part == Part::List);
   let folder = own_bar()
      && seen
         .iter()
         .filter(|seen| seen.part == Part::Folder)
         .filter_map(|seen| Style::over(seen.style))
         .any(|style| {
            let [wide, tall] = style.at.size.map(|side| px_of(style.read_length(side)));
            style.read(style.at.flex.direction) == COLUMN && wide.is_some() && tall.is_none()
         });
   if own_bar() && !flat() {
      for style in seen
         .iter()
         .filter(|seen| matches!(seen.part, Part::Folder | Part::List))
         .filter_map(|seen| Style::over(seen.style))
      {
         let [wide, tall] = style.at.size.map(|side| px_of(style.read_length(side)));
         match (wide, tall) {
            (Some(wide), None) if wide >= TILE_PX => {
               style.length(style.at.size[0], gpui_px(bar_height()))
            },
            (Some(wide), None) if folder => {
               style.length(style.at.size[0], gpui_px((wide * icons()).round()))
            },
            (None, None) if folder && style.read(style.at.flex.direction) == COLUMN => {
               let grown = (ICON_SIDE_PX * icons()).round() - ICON_SIDE_PX;
               style.lengths(
                  &style.at.flex.gap,
                  gpui_px(AROUND_FOLDER + extra_room() + grown),
               );
               style.length(style.at.margin[2], gpui_px(grown));
            },
            _ => {},
         }
      }
   }
   if folder && flat() {
      let icon = (ICON_SIDE_PX * icons()).round();
      let mut icon_done = false;
      for (part, style) in seen
         .iter()
         .filter(|seen| matches!(seen.part, Part::Folder | Part::List))
         .filter_map(|seen| Some((seen.part, Style::over(seen.style)?)))
      {
         let [wide, tall] = style.at.size.map(|side| px_of(style.read_length(side)));
         let column = style.read(style.at.flex.direction) == COLUMN;
         if part == Part::Folder && !icon_done && !column && tall.is_none() && wide.is_some() {
            style.length(style.at.max_size[0], gpui_px(icon + spacing()));
            icon_done = true;
         }
         if column {
            style.set(style.at.flex.direction, IN_ROW);
            if wide.is_some() {
               style.lengths(&style.at.flex.gap, gpui_px(0.0));
               style.length(style.at.min_size[1], gpui_px(icon + AROUND_FOLDER));
               style.set(style.at.flex.align, CENTERED_ITEMS);
            } else {
               let closer = gpui_px(icon + spacing() - TILE_PX);
               style.lengths(&style.at.flex.gap, closer);
               style.length(style.at.margin[1], closer);
               style.length(style.at.inset[0], gpui_px((ICON_SIDE_PX - icon) / 2.0));
            }
         }
         if wide.is_some() && tall.is_none() {
            style.length(style.at.size[0], AUTO);
         }
      }
   }
   let mut height = None;
   let mut changed = false;
   SIZES.with_borrow_mut(|sizes| {
      for seen in seen.iter().filter(|seen| seen.part == Part::Tile) {
         let Some(style) = Style::over(seen.style) else {
            continue;
         };
         let [Some(wide), Some(tall)] = style.at.size.map(|side| px_of(style.read_length(side)))
         else {
            continue;
         };
         if wide > tall {
            height = Some((tall * icons()).round());
         }
         if own_bar() {
            for (side, px) in [wide, tall]
               .into_iter()
               .enumerate()
               .skip(usize::from(wide > tall))
            {
               let px = gpui_px((px * icons()).round());
               style.length(style.at.min_size[side], px);
               style.length(style.at.max_size[side], px);
            }
         }
         if !sizes.iter().any(|(place, _)| *place == seen.place) {
            sizes.push((seen.place, [wide, tall]));
            changed = true;
         }
      }
   });
   if changed && own_bar() {
      crate::server_list::refilter();
   }
   seen.clear();
   SPARE.set(seen);
   (drawn, Entry {
      height,
      line,
      folder,
   })
}

type BuildMenuCall = unsafe extern "C" fn(*mut u8, *mut u8) -> *mut u8;

static ICON_BUILD: Original<BuildMenuCall> = Original::new();
static ICON_BYTES: OnceLock<usize> = OnceLock::new();

fn is_button(name: [u8; 24]) -> Option<usize> {
   let [length, name @ ..] = &name;
   let name = name.get(..usize::from(*length))?;
   BUTTON_ICONS.iter().position(|known| *known == name)
}

fn clear_tile(tile: &mut [f32; 9]) {
   let [some, colors @ ..] = tile;
   if some.to_bits() == 1 && colors.iter().all(|part| (0.0..=1.0).contains(part)) {
      colors[3] = 0.0;
      colors[7] = 0.0;
   }
}

unsafe extern "C" fn icon_detour(out: *mut u8, icon: *mut u8) -> *mut u8 {
   let bare = crate::mana_theme::bare_buttons();
   let has_shape = ICON_BYTES
      .get()
      .is_some_and(|&size| size >= ICON_SHAPE + size_of::<[u8; 9]>());
   if bare.contains(&true) && has_shape {
      unsafe {
         let shape = icon.add(ICON_SHAPE).cast::<[u8; 9]>().read();
         if shape[4..8] == RAIL_SHAPE
            && is_button(icon.add(ICON_LABEL).cast::<[u8; 24]>().read()).is_some_and(|at| bare[at])
         {
            let at = icon.add(ICON_TILE).cast::<[f32; 9]>();
            let mut tile = at.read_unaligned();
            clear_tile(&mut tile);
            at.write_unaligned(tile);
         }
      }
   }
   let round = ROUND.load(Ordering::Acquire);
   if scaled() || round {
      let shape = unsafe { icon.add(ICON_SHAPE).cast::<[u8; 9]>().read() };
      let side = f32::from(u16::from_le_bytes([shape[0], shape[1]]));
      if shape[4..8] == RAIL_SHAPE && (ICON_SIDE_PX..=FOLDER_PX).contains(&side) {
         unsafe {
            icon
               .add(ICON_SHAPE)
               .cast::<[u8; 2]>()
               .write(((side * icons()).round() as u16).to_le_bytes());
            if round && shape[8] == SQUARE {
               icon.add(ICON_SHAPE + 8).write(CIRCLE);
            }
         }
      }
   }
   unsafe { ICON_BUILD.function()(out, icon) }
}

#[cfg(all(windows, x86_desktop))]
mod tips {
   use std::{
      ptr,
      sync::atomic::Ordering,
   };

   use phoenix_hook::{
      image::Image,
      x86::copy_from_process,
   };
   use phoenix_runtime::{
      Edge,
      ScreenPart,
   };

   use super::{
      super::located::OrWarn as _,
      HEADER_HEIGHT,
      HEIGHT_OF_WINDOW,
      LazyMap,
      Original,
      WHAT,
      bar_height,
      bar_place,
      flat,
      layout,
      located,
   };

   const SHOWN: usize = 0;
   const MOVED: usize = 1;
   const TIP_AT: [([usize; 2], Option<usize>); 2] =
      [([0x138, 0x140], Some(0xba)), ([0x30, 0x20], None)];
   const TIP_REACH: usize = 0x1000;
   const TIP_LEFT: u8 = 2;
   const TIP_ABOVE: u8 = 0;
   const TIP_BELOW: u8 = 1;
   const TIP_RIGHT: u8 = 3;

   type TipsCall = unsafe extern "C" fn(*const usize, usize, usize, usize) -> usize;

   static TIPS: [Original<TipsCall>; 2] = [const { Original::new() }; 2];

   unsafe extern "C" fn tip<const WHEN: usize>(
      asked: *const usize,
      layer: usize,
      kind: usize,
      cx: usize,
   ) -> usize {
      if flat() {
         let (places, shape) = TIP_AT[WHEN];
         unsafe { turn_tip(asked, places, shape) };
      }
      unsafe { TIPS[WHEN].function()(asked, layer, kind, cx) }
   }

   fn held_bytes<const N: usize>(at: usize) -> Option<[u8; N]> {
      copy_from_process(at, N)?.try_into().ok()
   }

   fn held_word(at: usize) -> Option<usize> {
      held_bytes(at).map(usize::from_ne_bytes)
   }

   fn held_floats(at: usize) -> Option<[f32; 4]> {
      let held = held_bytes::<16>(at)?;
      Some(std::array::from_fn(|index| {
         f32::from_ne_bytes([0, 1, 2, 3].map(|byte| held[index * 4 + byte]))
      }))
   }

   unsafe fn turn_tip(asked: *const usize, [bounds, side]: [usize; 2], shape: Option<usize>) {
      let Some(held) = held_word(asked.addr()) else {
         return;
      };
      let (Some(bounds), Some(side)) = (held_word(held + bounds), held_word(held + side)) else {
         return;
      };
      if bounds.abs_diff(side) > TIP_REACH {
         return;
      }
      let (Some([left, top, _, tall]), Some([before @ (TIP_LEFT | TIP_RIGHT)])) =
         (held_floats(bounds), held_bytes::<1>(side))
      else {
         return;
      };
      let shape = shape.map(|shape| held + shape);
      if shape.is_some_and(|shape| held_bytes(shape) != Some([before])) {
         return;
      }
      let place = bar_place();
      let window =
         layout::size_of_window()[1].max(f32::from_bits(HEIGHT_OF_WINDOW.load(Ordering::Acquire)));
      let [first, last] = layout::solved()
         .and_then(|solved| solved.rect(ScreenPart::Servers))
         .map_or_else(
            || {
               if place == Edge::Top {
                  [0.0, bar_height() + HEADER_HEIGHT]
               } else {
                  [window - bar_height(), window]
               }
            },
            |bar| [bar.top, bar.bottom()],
         );
      if left.is_finite() && top >= first - 1.0 && top + tall <= last + 1.0 {
         let turned = if place == Edge::Top {
            TIP_BELOW
         } else {
            TIP_ABOVE
         };
         for at in [Some(side), shape].into_iter().flatten() {
            unsafe { ptr::with_exposed_provenance_mut::<u8>(at).write(turned) };
         }
      }
   }

   pub fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
      let tips = located::RAIL_TIPS.get(ix);
      if let Some(found) = tips.or_warn(WHAT, "server names open beside the icon") {
         unsafe {
            TIPS[SHOWN].at_entry(image, found.shown, tip::<SHOWN>, "server names shown");
            TIPS[MOVED].at_entry(image, found.moved, tip::<MOVED>, "server names moved");
         }
      }
   }
}

fn size_part(div: &mut BareBox, place: *const c_void) {
   let watching = watching();
   if !watching && !own_bar() {
      return;
   }
   let known = SIZES.with_borrow(|sizes| {
      sizes
         .iter()
         .find(|(known, _)| *known == place.addr())
         .map(|(_, size)| *size)
   });
   if !watching && known.is_none() {
      if AFTER_TILE.get()
         && (source_of(place).ends_with(FOLDER_SOURCE) || source_of(place).ends_with(GRAB_FROM))
      {
         dress_box(div, |style| {
            let icon = (ICON_SIDE_PX * icons()).round();
            if flat() {
               style.length(style.at.max_size[0], gpui_px(icon + spacing()));
            } else {
               style.length(style.at.min_size[1], gpui_px(icon));
               style.length(style.at.max_size[1], gpui_px(icon));
            }
         });
      }
      return;
   }
   let wide = known.is_some_and(|[wide, tall]| wide > tall);
   dress_box(div, |style| {
      if let Some(size) = known
         && own_bar()
      {
         for (side, px) in size.into_iter().enumerate() {
            let px = if wide && side == 0 {
               gpui_px(if flat() {
                  (ICON_SIDE_PX * icons()).round() + spacing()
               } else {
                  bar_height()
               })
            } else {
               gpui_px((px * icons()).round())
            };
            style.length(style.at.min_size[side], px);
            style.length(style.at.max_size[side], px);
         }
      }
      WATCHED.with_borrow_mut(|watched| {
         if let Some(watched) = watched {
            watched.push(Seen {
               place: place.addr(),
               part:  part_of(place),
               style: style.start(),
            });
         }
      });
   });
   if !watching {
      if !wide {
         crate::server_list::mark_loose(div);
      }
      AFTER_TILE.set(true);
   }
}

pub fn extra_room() -> f32 {
   spacing() - ServerBar::default().spacing
}

pub fn spacing() -> f32 {
   f32::from_bits(SPACING.load(Ordering::Acquire)) + ServerBar::default().spacing
}

fn scaled() -> bool {
   (icons() - 1.0).abs() > f32::EPSILON
}

fn px_of(length: u64) -> Option<f32> {
   let [kind, value] = [length as u32, (length >> 32) as u32];
   (kind == 0)
      .then(|| f32::from_bits(value))
      .filter(|value| value.is_finite() && *value > 0.0)
}

fn part_of(place: *const c_void) -> Part {
   let file = source_of(place);
   [
      (TILE_SOURCE, Part::Tile),
      (LIST_FROM, Part::List),
      (FOLDER_SOURCE, Part::Folder),
   ]
   .into_iter()
   .find_map(|(source, part)| file.ends_with(source).then_some(part))
   .unwrap_or(Part::Other)
}

fn source_of(place: *const c_void) -> &'static [u8] {
   unsafe {
      let text = place.cast::<*const u8>().read();
      let len = place.cast::<usize>().add(1).read();
      if text.is_null() || len > LONGEST_PATH {
         return &[];
      }
      std::slice::from_raw_parts(text, len)
   }
}

pub fn flat() -> bool {
   match LAID.load(Ordering::Acquire) {
      NOT_LAID => FLAT.load(Ordering::Acquire) != 0,
      laid => laid == LAID_FLAT,
   }
}

pub fn follow_bar(bar: Option<Rect>) {
   LAID.store(
      bar.map_or(NOT_LAID, |bar| {
         if bar.wide > bar.tall {
            LAID_FLAT
         } else {
            LAID_TALL
         }
      }),
      Ordering::Release,
   );
}

fn dress_window(div: &mut BareBox) {
   let frame = locked(&SURFACES)
      .map(|surfaces| surfaces.frame)
      .filter(|frame| *frame != 0);
   let picture = crate::picture::shown(None).and_then(|shown| {
      match shown.window_place() {
         Some(place) => {
            image_within(
               &shown.url,
               shown.strength,
               [FULL_WIDTH; 2],
               place.map(share_done),
            )
         },
         None => image_behind(&shown.url, shown.strength),
      }
   });
   let shows_desktop = glass::shows_desktop();
   let ground = frame.map(|frame| if shows_desktop { frame } else { frame | SOLID });
   if let Some(ground) = ground.filter(|ground| ground & SOLID != 0)
      && let Some(mut behind) = color_behind(argb_as_hsla(ground), [0.0; 4], 0.0)
   {
      append_any(div, &mut behind);
   }
   if let Some(mut picture) = picture {
      append_any(div, &mut picture);
      if let Some(frame) = frame.filter(|frame| frame & SOLID != 0)
         && let Some(mut tint) = color_behind(argb_as_hsla(frame), [0.0; 4], 0.0)
      {
         append_any(div, &mut tint);
      }
   }
}

fn width_of_panel() -> f32 {
   let rail = if apart() { rail_wide() } else { 0.0 };
   crate::sidebar::last_width() + second_bar() - rail - 2.0 * PANEL_MARGIN
}

fn height_of_panel() -> f32 {
   if let Some(panel) = layout::solved().and_then(|_| layout::measured(ScreenPart::Panel)) {
      return panel.tall;
   }
   let seen = f32::from_bits(PANEL_SEEN.load(Ordering::Acquire));
   if glass::is_worn() && seen > 0.0 {
      return seen;
   }
   f32::from_bits(HEIGHT_OF_PANEL.load(Ordering::Acquire))
}

pub fn saw_panel(tall: f32) {
   remember(&PANEL_SEEN, tall);
}

pub fn saw_page(is_bare: bool) {
   remember(&ROOM_AROUND_PAGE, if is_bare { half_gap() } else { 0.0 });
}

fn room_around_page() -> f32 {
   if has_panes() {
      f32::from_bits(ROOM_AROUND_PAGE.load(Ordering::Acquire))
   } else {
      0.0
   }
}

pub fn panel_place() -> [f32; 2] {
   [PANEL_MARGIN, width_of_panel()]
}

pub fn known_width() -> f32 {
   let [measured, _] = layout::size_of_window();
   if measured >= 1.0 {
      return measured;
   }
   f32::from_bits(WINDOW_WIDTH.load(Ordering::Acquire))
}

fn holds_glass() -> bool {
   glass::is_worn() && layout::solved().is_none()
}

fn dress_head(div: &mut BareBox, source: &[u8], before_tools: bool) {
   let [is_tool, is_search] = [HEAD_TOOLS, HEAD_SEARCH].map(|file| source.ends_with(file));
   let side = if is_tool {
      HEAD.set(Some(false));
      before_tools.then_some(1)
   } else if is_search {
      HEAD.set(None);
      Some(3)
   } else {
      None
   };
   let beside = BESIDE.get();
   if let Some(side) = side {
      dress_box(div, |style| {
         let margin = style.at.margin[side];
         if is_search {
            let wider = beside.past_members();
            if wider > 0.0 {
               style.length(style.at.min_size[0], gpui_px(USUAL_SEARCH + wider));
            }
            style.length(margin, gpui_px(TOOLS_INSIDE));
         } else {
            let further = match beside {
               Beside::Nothing | Beside::Thread => FREE_CORNER,
               _ => beside.past_members(),
            };
            style.length(margin, gpui_px(TOOLS_INSIDE + further));
         }
      });
   }
}

fn has_panes() -> bool {
   holds_glass() && half_gap() > 0.0 && !under_panel()
}

fn list_reserve() -> f32 {
   height_of_panel() - PANEL_MARGIN
}

fn past_list() -> f32 {
   (list_reserve() - PANEL_MARGIN).max(0.0)
}

fn past_panel() -> f32 {
   height_of_panel() + 0.75 * PANEL_MARGIN - list_reserve()
}

fn half_gap() -> f32 {
   locked(&SURFACES).map_or(0.0, |surfaces| limited(surfaces.gap, MOST_GAP) / 2.0)
}

pub fn measure(window: usize, bounds: [f32; 4], behavior: u64) {
   if layout::measure(window, bounds) {
      return;
   }
   if layout::solved().is_some() {
      return;
   }
   let [left, top, wide, tall] = bounds;
   if left == 0.0 && top == 0.0 && tall > SMALLEST_WINDOW {
      HEIGHT_OF_WINDOW.store(tall.to_bits(), Ordering::Release);
      remember(&WINDOW_WIDTH, wide);
   }
   if close(wide, DIVIDER_WIDTH)
      && top < HEADER_HEIGHT
      && close(
         top + tall,
         f32::from_bits(HEIGHT_OF_WINDOW.load(Ordering::Acquire)),
      )
   {
      remember(&BODY_HEIGHT, tall);
   }
   if behavior == BLOCKS_MOUSE
      && close(wide, width_of_panel())
      && tall < MOST_PANEL_HEIGHT
      && let Some(tall) = whole_panel(bounds)
   {
      remember(&HEIGHT_OF_PANEL, tall);
   }
}

fn remember(held: &AtomicU32, tall: f32) {
   static REDRAWS: Mutex<layout::Redraws> = Mutex::new(layout::Redraws::new());
   let before = f32::from_bits(held.swap(tall.to_bits(), Ordering::AcqRel));
   if !close(before, tall) && locked(&REDRAWS).allow(Instant::now()) {
      crate::accessories::redraw_all_windows();
   }
}

fn close(left: f32, right: f32) -> bool {
   (left - right).abs() <= 1.0
}

fn whole_panel([left, top, _, tall]: [f32; 4]) -> Option<f32> {
   static OUTER: Mutex<Option<([f32; 3], Instant)>> = Mutex::new(None);
   let mut outer = locked(&OUTER);
   let around = outer
      .take()
      .filter(|([outer_left, outer_top, outer_bottom], at)| {
         at.elapsed() < SAME_FRAME
            && close(left, *outer_left)
            && top >= *outer_top
            && close(top + tall, *outer_bottom)
      });
   if around.is_none() {
      *outer = Some(([left, top, top + tall], Instant::now()));
   }
   around.map(|([_, outer_top, outer_bottom], _)| outer_bottom - outer_top)
}

fn under_panel() -> bool {
   PANEL_ON_TOP.load(Ordering::Acquire)
      && (layout::solved().is_none() || !layout::is_moved(ScreenPart::Panel))
}

fn lowered_by(rail: bool, gap: f32) -> f32 {
   let header = if rail { HEADER_HEIGHT } else { 0.0 };
   header + height_of_panel() + 1.5 * PANEL_MARGIN + gap
}

fn free_a_slot(div: &mut BareBox, id: &[u8]) {
   if let Some(solved) = layout::solved() {
      if id != b"channels" {
         return;
      }
      let covered = covers(&solved, ScreenPart::Channels);
      let gap = half_gap();
      dress_box(div, |style| {
         let [top, _, bottom, _] = style.at.margin;
         if covered && under_panel() {
            style.length(top, gpui_px(lowered_by(false, gap)));
         }
         if !covered || under_panel() {
            style.length(bottom, gpui_px(gap - list_reserve()));
         }
      });
      return;
   }
   let rail = id == b"rail";
   if id == b"channels" && glass::is_worn() && !under_panel() {
      dress_box(div, |style| {
         let [_, _, bottom, _] = style.at.margin;
         style.length(
            bottom,
            gpui_px(height_of_panel() + PANEL_MARGIN + 2.0 * half_gap() - past_list()),
         );
      });
      return;
   }
   if !under_panel() || (id != b"channels" && (!rail || apart())) {
      return;
   }
   let gap = half_gap();
   dress_box(div, |style| {
      let [top, _, bottom, _] = style.at.margin;
      style.length(top, gpui_px(lowered_by(rail, gap)));
      if !rail {
         style.length(bottom, gpui_px(gap - list_reserve()));
      }
   });
}

fn glass_rail() -> Option<[f32; 2]> {
   let gap = half_gap();
   let is_glass = glass::is_worn() && !apart() && !under_panel() && gap > 0.0;
   is_glass.then(|| [gap, 2.0_f32.mul_add(PANEL_MARGIN, gap)])
}

fn lay_servers(div: &mut BareBox, inset: [f32; 4]) {
   let Some(surfaces) = surfaces().filter(|surfaces| surfaces.servers >> 24 > 0) else {
      return;
   };
   let round = limited(surfaces.round, MOST_ROUND);
   if let Some(mut behind) = color_behind(argb_as_hsla(surfaces.servers), inset, round) {
      append_any(div, &mut behind);
      glass::lay_on(div, inset, round);
   }
}

#[cfg(all(windows, x86_desktop))]
pub fn lay_second_bar(holder: &mut BareBox) {
   let gap = half_gap();
   let Some([top, below]) = glass_rail() else {
      dress_box(holder, |style| {
         style.length(style.at.padding[2], gpui_px(under_list()));
      });
      return;
   };
   let end = below + gap;
   lay_servers(holder, [top, gap, end, gap]);
   dress_box(holder, |style| {
      style.length(style.at.padding[0], gpui_px(gap + PANEL_MARGIN));
      style.length(style.at.padding[2], gpui_px(end));
   });
}

fn dress_rail(div: &mut BareBox) {
   let gap = half_gap();
   let glassy = glass_rail();
   let (top, below) = if let Some([top, below]) = glassy {
      (top, below)
   } else if under_panel() && !apart() {
      (lowered_by(true, gap), -list_reserve())
   } else if apart() || gap == 0.0 {
      (gap, -list_reserve())
   } else {
      (gap, past_panel())
   };
   let tall = layout::solved()
      .and_then(|solved| solved.rect(ScreenPart::Servers))
      .map_or_else(
         || f32::from_bits(BODY_HEIGHT.load(Ordering::Acquire)),
         |bar| bar.tall,
      );
   let longer = apart() && tall > 0.0;
   let end = if longer { gap } else { below + gap };
   lay_servers(div, [top, gap, end, gap]);
   dress_box(div, |style| {
      if longer {
         style.length(style.at.min_size[1], gpui_px(tall));
      }
      let padding = if longer {
         2.0 * gap
      } else if under_panel() {
         top + end + gap
      } else if glassy.is_some() {
         end
      } else if gap > 0.0 {
         end + gap
      } else {
         return;
      };
      style.length(style.at.padding[2], gpui_px(padding.max(0.0)));
      if glassy.is_some() {
         style.length(style.at.padding[0], gpui_px(gap + PANEL_MARGIN));
      }
   });
}

fn paint_page(div: &mut BareBox, color: u32, inset: [f32; 4], round: f32) {
   let round = limited(round, MOST_ROUND);
   if color >> 24 > 0
      && let Some(mut behind) = color_behind(argb_as_hsla(color), inset, round)
   {
      append_any(div, &mut behind);
      glass::lay_on(div, inset, round);
   }
}

fn paint(div: &mut BareBox, id: &[u8]) {
   if !matches!(
      id,
      b"rail"
         | b"channels"
         | b"chat-pane"
         | b"member-list-aside"
         | b"dm-profile-aside"
         | b"side-panel-search"
         | b"forum-page"
         | b"friends-main"
         | b"profile-popout"
   ) {
      return;
   }
   let Some(surfaces) = *locked(&SURFACES) else {
      return;
   };
   let gap = limited(surfaces.gap, MOST_GAP) / 2.0;
   let color = match id {
      b"rail" if gap <= 0.0 => return,
      b"rail" => {
         dress_box(div, |style| {
            let [top, _, bottom, _] = style.at.margin;
            style.lengths(&[top, bottom], gpui_px(gap));
         });
         return;
      },
      b"channels" => surfaces.channels,
      b"chat-pane" => surfaces.chat,
      b"member-list-aside" => surfaces.members,
      b"dm-profile-aside" | b"side-panel-search" if !has_panes() => return,
      b"dm-profile-aside" | b"side-panel-search" => surfaces.members,
      b"forum-page" | b"friends-main" if has_panes() => {
         let is_forum = id == b"forum-page";
         let top = if is_forum { gap - HEADER_HEIGHT } else { gap };
         let inset = [top, gap, gap, gap];
         paint_page(div, page_mark(surfaces.chat), inset, surfaces.round);
         dress_box(div, |style| {
            let [top, right, bottom, _] = style.at.padding;
            style.lengths(&[right, bottom], gpui_px(gap));
            if !is_forum {
               style.length(top, gpui_px(HEADER_DROP));
            }
         });
         return;
      },
      b"forum-page" | b"friends-main" => {
         paint_page(div, surfaces.chat, [gap; 4], surfaces.round);
         return;
      },
      b"profile-popout" if surfaces.profile == 0 || glass::is_worn() => return,
      b"profile-popout" => {
         dress_box(div, |style| {
            style.plain_ground(argb_as_hsla(card_mark(surfaces.profile)))
         });
         return;
      },
      _ => return,
   };
   let round = limited(surfaces.round, MOST_ROUND);
   let inset = if has_panes() {
      Some(match id {
         b"channels" => [-HEADER_HEIGHT - HEADER_DROP, 0.0, past_list(), 0.0],
         b"dm-profile-aside" | b"side-panel-search" => [gap - HEADER_HEIGHT, gap, gap, gap],
         _ => [-HEADER_HEIGHT, 0.0, 0.0, 0.0],
      })
   } else {
      (id == b"channels" && gap > 0.0 && under_panel()).then(|| [0.0, 0.0, list_reserve(), 0.0])
   };
   if let Some(inset) = inset
      && color >> 24 > 0
      && let Some(mut behind) = color_behind(argb_as_hsla(color), inset, round)
   {
      append_any(div, &mut behind);
      glass::lay_on(div, inset, round);
   } else if color >> 24 > 0 && inset.is_none() {
      glass::lay_on(div, [0.0; 4], round);
   }
   if id == b"side-panel-search" {
      return;
   }
   dress_box(div, |style| {
      if color >> 24 > 0 && inset.is_none() {
         style.plain_ground(argb_as_hsla(color));
      }
      if round > 0.0 {
         style.lengths(&style.at.border.corners, gpui_px(round));
      }
      let is_beside = matches!(id, b"member-list-aside" | b"dm-profile-aside");
      if gap > 0.0 && (!is_beside || SIDE.get().is_none()) {
         style.lengths(&style.at.margin, gpui_px(gap));
         if id == b"chat-pane" && IN_THREAD.take() {
            style.length(style.at.margin[3], gpui_px(0.0));
         }
         if id == b"channels" && holds_glass() {
            let [_, right, _, left] = style.at.margin;
            let past = if has_panes() { -NARROWER } else { 0.0 };
            style.lengths(&[right, left], gpui_px(past));
         }
      }
      if id == b"member-list-aside" && has_panes() {
         style.length(style.at.padding[2], gpui_px(0.0));
      }
      if gap > 0.0 && id == b"member-list-aside" {
         style.length(style.at.max_size[0], gpui_px(MEMBERS_WIDTH - 2.0 * gap));
      }
   });
}

const fn limited(value: f32, most: f32) -> f32 {
   if value.is_finite() {
      value.clamp(0.0, most)
   } else {
      0.0
   }
}

fn install_bars(image: &Image<'static>, ix: &LazyMap<'_>) {
   let body = located::BODY_LAYOUT.get(ix);
   let Some(body) = body.or_warn(WHAT, "the bars stay where Discord puts them") else {
      return;
   };
   let row = FOUND.get_or_init(|| body).func;
   if unsafe { ROW.at_entry(image, row, row_detour, WHAT) } {
      log::info!("arrange: hooked the window row @ {row:#x}");
   }
   let sidebar = located::CHANNEL_SIDEBAR.get(ix);
   if let Some(found) = sidebar.or_warn(WHAT, "your panel stays where Discord puts it")
      && !unsafe { RAIL.at_entry(image, found.rail, rail_detour, "server bar width") }
   {
      RAIL.point_at(found.rail);
   }
}

fn covers(solved: &Solved, part: ScreenPart) -> bool {
   let (Some(panel), Some(area)) = (solved.rect(ScreenPart::Panel), solved.rect(part)) else {
      return false;
   };
   let at_end = panel.bottom() > area.bottom() - 1.0 && panel.top < area.bottom();
   let under_header = under_panel() && close(panel.top, area.top + HEADER_HEIGHT);
   !layout::is_free(ScreenPart::Panel)
      && panel.left < area.right()
      && area.left < panel.right()
      && (at_end || under_header)
}

pub fn apart() -> bool {
   if let Some(solved) = layout::solved() {
      return !covers(&solved, ScreenPart::Servers);
   }
   flat() || SERVERS_RIGHT.load(Ordering::Acquire) != CHANNELS_RIGHT.load(Ordering::Acquire)
}

pub fn apply(arrangement: &Arrangement) {
   let mut picture = locked(&PICTURE);
   if *picture != arrangement.picture {
      picture.clone_from(&arrangement.picture);
      crate::picture::show(picture.clone());
   }
   drop(picture);
   set_surfaces(arrangement.surfaces);
   crate::sidebar::stretch(arrangement.channels_width);
   set_sides(
      arrangement.servers_right,
      arrangement.channels_right,
      arrangement.members_left,
      arrangement.panel_on_top,
   );
}

pub fn surfaces() -> Option<Surfaces> {
   *locked(&SURFACES)
}

pub fn set_surfaces(surfaces: Option<Surfaces>) {
   let mut held = locked(&SURFACES);
   if *held != surfaces {
      *held = surfaces;
      drop(held);
      crate::accessories::redraw_all_windows();
   }
}

pub fn set_sides(
   servers_right: bool,
   channels_right: bool,
   members_left: bool,
   panel_on_top: bool,
) {
   let servers_right = locked(&BAR).map_or(servers_right, |bar| bar.place == Edge::Right);
   let servers = SERVERS_RIGHT.swap(servers_right, Ordering::AcqRel) != servers_right;
   let channels = CHANNELS_RIGHT.swap(channels_right, Ordering::AcqRel) != channels_right;
   let members = MEMBERS_LEFT.swap(members_left, Ordering::AcqRel) != members_left;
   let panel = PANEL_ON_TOP.swap(panel_on_top, Ordering::AcqRel) != panel_on_top;
   if servers || channels || members || panel {
      crate::accessories::redraw_all_windows();
   }
}

unsafe extern "C" fn row_detour(root: *mut u8, slots: *const c_void, cx: *const c_void) -> *mut u8 {
   #[cfg(all(windows, x86_desktop))]
   crate::redraw::capture_listed(crate::redraw::Target::WindowRow);
   let built = unsafe { ROW.function()(root, slots, cx) };
   if !built.is_null() {
      let free = panic::catch_unwind(AssertUnwindSafe(|| unsafe { rearrange(built) }));
      if free.unwrap_or(false) {
         #[cfg(all(windows, x86_desktop))]
         crate::folders::free_a_slot(None);
         return built;
      }
   }
   let servers = SERVERS_RIGHT.load(Ordering::Acquire);
   let channels = CHANNELS_RIGHT.load(Ordering::Acquire);
   let turned = flat() || servers || channels || PANEL_ON_TOP.load(Ordering::Acquire);
   if turned && !built.is_null() {
      let _ = panic::catch_unwind(AssertUnwindSafe(|| unsafe {
         turn(built, servers, channels)
      }));
   }
   #[cfg(all(windows, x86_desktop))]
   if !built.is_null() {
      let plain = !turned && !own_bar() && !layout::active();
      let widened = panic::catch_unwind(AssertUnwindSafe(|| unsafe { widen(built, plain) }));
      if widened.is_err() {
         crate::folders::free_a_slot(None);
      }
   }
   built
}

#[cfg(all(windows, x86_desktop))]
unsafe fn widen(root: *mut u8, plain: bool) {
   let found = FOUND.get().filter(|_| plain);
   let slot = found.and_then(|found| Some((found, unsafe { bar_style(root, found) }?)));
   let rail = rail_wide();
   let room = crate::folders::free_a_slot(slot.as_ref().map(|_| rail));
   let Some((found, slot)) = slot.filter(|_| room > 0.0) else {
      return;
   };
   slot.length(slot.at.size[0], gpui_px(rail + room));
   slot.float(slot.at.flex.shrink, 0.0);
   let Some(body) = (unsafe { children(root, found) })
      .last()
      .and_then(|&column| unsafe { children(column, found) }.last().copied())
   else {
      return;
   };
   for child in unsafe { children(body, found) } {
      unsafe { styled(child, found, |style| widen_panel(style, room)) };
   }
}

#[cfg(all(windows, x86_desktop))]
fn widen_panel(style: &Style, room: f32) {
   if style.read(style.at.position) != ABSOLUTE {
      return;
   }
   let [_, _, _, left] = style.at.inset;
   let start = style.read_length(left);
   if start as u32 != 0 {
      return;
   }
   let set = px_of(style.read_length(style.at.size[0]));
   let [start, wide] = crate::folders::panel_place(
      f32::from_bits((start >> 32) as u32),
      set.unwrap_or(0.0),
      room,
   );
   style.length(left, gpui_px(start));
   if set.is_some() {
      style.length(style.at.size[0], gpui_px(wide));
   }
}

fn rail_px() -> f32 {
   if flat() { rail_wide() } else { usual_bar_px() }
}

fn live_window() -> [f32; 2] {
   let measured = layout::size_of_window();
   #[cfg(windows)]
   if let Some(live) = crate::system::size_inside()
      && measured[0] >= 1.0
      && (live[0] - measured[0]).abs() < LIVE_REACH
      && (live[1] - measured[1]).abs() < LIVE_REACH
   {
      layout::set_resizing(!close(live[0], measured[0]) || !close(live[1], measured[1]));
      return live;
   }
   layout::set_resizing(false);
   measured
}

fn scene(channels: bool) -> Option<Scene> {
   let window = live_window();
   if window[0] < 1.0 {
      return None;
   }
   let usual = usual_rail()?;
   let mut present = [true; ScreenPart::ALL.len()];
   present[ScreenPart::Channels as usize] = channels;
   present[ScreenPart::Members as usize] = layout::members_shown() && PAGE.is_hooked();
   let tall = |part, otherwise| layout::measured(part).map_or(otherwise, |rect: Rect| rect.tall);
   Some(Scene {
      window,
      usual: Usual {
         servers:     usual_bar_px().max(usual) + second_bar(),
         servers_bar: usual_bar_px(),
         channels:    crate::sidebar::last_width() - rail_px(),
         members:     USUAL_MEMBERS,
         panel:       [
            crate::sidebar::last_width() + second_bar(),
            tall(ScreenPart::Panel, USUAL_PANEL_HEIGHT) + PANEL_MARGIN,
         ],
         title:       USUAL_TITLE,
         message:     tall(ScreenPart::MessageBox, USUAL_MESSAGE),
      },
      servers: match FLAT.load(Ordering::Acquire) {
         AT_BOTTOM => Edge::Bottom,
         AT_TOP => Edge::Top,
         _ if SERVERS_RIGHT.load(Ordering::Acquire) => Edge::Right,
         _ => Edge::Left,
      },
      channels: if CHANNELS_RIGHT.load(Ordering::Acquire) {
         Edge::Right
      } else {
         Edge::Left
      },
      panel_up: PANEL_ON_TOP.load(Ordering::Acquire),
      pane: layout::measured(ScreenPart::Chat),
      present,
   })
}

unsafe fn rearrange(root: *mut u8) -> bool {
   if !layout::used() {
      if layout::rest() {
         crate::sidebar::force(None);
      }
      return false;
   }
   let parts = || {
      let found = FOUND.get()?;
      let column = *unsafe { children(root, found) }.last()?;
      let body = *unsafe { children(column, found) }.last()?;
      let bar = unsafe { bar_style(root, found) }?;
      Some((found, column, body, bar))
   };
   let has_list = parts().is_some_and(|(found, _, body, _)| {
      unsafe { children(body, found) }
         .into_iter()
         .any(|node| unsafe { styled(node, found, |style| style.read(style.at.position) != ABSOLUTE) } == Some(true))
   });
   if !layout::active() {
      crate::sidebar::force(None);
      if let Some(scene) = scene(has_list) {
         layout::follow(&scene);
      }
      return false;
   }
   let Some((found, column, body, bar)) = parts() else {
      layout::rest();
      return false;
   };
   let floats = |node: *mut u8| {
      unsafe {
         styled(node, found, |style| {
            style.read(style.at.position) == ABSOLUTE
         })
      }
      .unwrap_or(false)
   };
   let held = unsafe { children(body, found) };
   let list = held.iter().copied().find(|&node| !floats(node));
   let panel = held.iter().copied().find(|&node| floats(node));
   let Some(solved) = scene(has_list).and_then(|scene| layout::follow(&scene)) else {
      return false;
   };
   crate::sidebar::force(
      solved
         .rect(ScreenPart::Channels)
         .map(|list| rail_px() + list.wide),
   );
   let origin = layout::body_origin().unwrap_or([0.0, USUAL_TITLE]);
   let reserve = if covers(&solved, ScreenPart::Servers) && !solved.flat() {
      list_reserve()
   } else {
      0.0
   };
   let bar_rect = solved.rect(ScreenPart::Servers).map(|rect| {
      Rect {
         tall: rect.tall - reserve,
         ..rect
      }
   });
   put(&bar, bar_rect, origin);
   if let Some(rect) = solved.rect(ScreenPart::Servers)
      && rect.tall >= rect.wide
   {
      let spare = ((rect.wide - usual_bar_px()) / 2.0).max(0.0);
      bar.lengths(&[bar.at.padding[1], bar.at.padding[3]], gpui_px(spare));
   }
   let chat = solved.rect(ScreenPart::Chat);
   let middle = chat.unwrap_or(Rect {
      left: OUTSIDE,
      ..solved.middle
   });
   unsafe { styled(column, found, |style| put(style, Some(middle), origin)) };
   let from_below = |style: &Style, rect: Rect| {
      let [top, right, bottom, left] = style.at.inset;
      style.set(style.at.position, ABSOLUTE);
      style.lengths(&[top, right], UNSET);
      style.length(left, gpui_px(rect.left - middle.left));
      style.length(bottom, gpui_px(middle.bottom() - rect.bottom()));
   };
   let gone = Rect {
      left: OUTSIDE,
      wide: 300.0,
      tall: 300.0,
      ..Rect::default()
   };
   if let Some(list) = list {
      let rect = solved.rect(ScreenPart::Channels).unwrap_or(gone);
      unsafe {
         styled(list, found, |style| {
            from_below(style, rect);
            style.length(style.at.size[0], gpui_px(rect.wide));
            style.length(style.at.size[1], gpui_px(rect.tall));
         })
      };
   }
   if let Some(panel) = panel {
      let rect = solved.rect(ScreenPart::Panel).unwrap_or(gone);
      unsafe { styled(panel, found, |style| from_below(style, rect)) };
   }
   if layout::is_free(ScreenPart::Channels) || layout::is_free(ScreenPart::Panel) {
      unsafe { draw_last_first(body, found) };
   }
   if layout::is_free(ScreenPart::Servers) || solved.flat() {
      unsafe { draw_later(root, found, 0) };
   }
   true
}

unsafe fn draw_later(node: *mut u8, found: &BodyLayout, at: usize) {
   let Some((start, count)) = (unsafe { slots(node, found) }) else {
      return;
   };
   if at + 1 < count {
      unsafe {
         ptr::swap_nonoverlapping(start.add(at * CHILD), start.add((at + 1) * CHILD), CHILD)
      };
   }
}

unsafe fn draw_last_first(node: *mut u8, found: &BodyLayout) {
   let Some((start, count)) = (unsafe { slots(node, found) }) else {
      return;
   };
   for at in (1..count).rev() {
      unsafe {
         ptr::swap_nonoverlapping(start.add(at * CHILD), start.add((at - 1) * CHILD), CHILD)
      };
   }
}

#[derive(Default)]
pub struct Areas {
   list:  [[f32; 4]; ScreenPart::ALL.len()],
   count: usize,
}

impl std::ops::Deref for Areas {
   type Target = [[f32; 4]];

   fn deref(&self) -> &Self::Target {
      &self.list[..self.count]
   }
}

pub fn tinted_areas() -> [Option<([f32; 4], u32)>; 2] {
   let Some(over) = crate::mana_theme::over_gradient() else {
      return [None; 2];
   };
   [
      (ScreenPart::Panel, over.panel),
      (ScreenPart::MessageBox, over.field),
   ]
   .map(|(part, color)| {
      let edge = if part == ScreenPart::Panel {
         PANEL_MARGIN
      } else {
         0.0
      };
      let rect = layout::rect_of(part)?;
      Some((
         [
            rect.left + edge,
            rect.top,
            2.0f32.mul_add(-edge, rect.wide),
            rect.tall - edge,
         ],
         color?,
      ))
   })
}

pub fn picture_areas() -> Areas {
   let mut areas = Areas::default();
   if !layout::pictured() {
      return areas;
   }
   for part in ScreenPart::ALL {
      if !layout::piece(part).is_some_and(|piece| piece.pictured) || !crate::picture::is_shown(part)
      {
         continue;
      }
      if let Some(rect) = layout::rect_of(part) {
         let edge = if part == ScreenPart::Panel {
            PANEL_MARGIN
         } else {
            0.0
         };
         areas.list[areas.count] = [
            rect.left + edge,
            rect.top,
            2.0f32.mul_add(-edge, rect.wide),
            rect.tall - edge,
         ];
         areas.count += 1;
      }
   }
   areas
}

fn backing(frame: u32) -> [f32; 4] {
   const NEARLY_SOLID: u32 = 0xFE00_0000;
   if frame != 0 {
      return argb_as_hsla(frame & !SOLID | NEARLY_SOLID);
   }
   let back = crate::mana_theme::velacord_palette().raised_back;
   faded(crate::mana_theme::color_as_hsla(back), 254.0 / 255.0)
}

fn window_behind(
   [left, top]: [f32; 2],
   [wide, tall]: [f32; 2],
   place: Option<[f32; 4]>,
) -> [f32; 4] {
   let [across, down, broad, high] = place.unwrap_or([0.0, 0.0, 1.0, 1.0]);
   [
      across.mul_add(wide, -left),
      down.mul_add(tall, -top),
      broad * wide,
      high * tall,
   ]
}

fn lay_under(div: &mut BareBox, corner: [f32; 2], size: [f32; 2], round: f32) {
   let frame = surfaces().map_or(0, |surfaces| surfaces.frame);
   if let Some(mut behind) = shield(backing(frame), size, round) {
      append_any(div, &mut behind);
   }
   let Some(shown) = crate::picture::shown(None) else {
      return;
   };
   let place = window_behind(corner, layout::size_of_window(), shown.window_place());
   if let Some(mut picture) = image_within(
      &shown.url,
      shown.strength,
      size.map(gpui_px),
      place.map(gpui_px),
   ) {
      append_any(div, &mut picture);
   }
   if frame & SOLID != 0
      && let Some(mut tint) = shield(argb_as_hsla(frame), size, round)
   {
      append_any(div, &mut tint);
   }
}

#[cfg(x86_desktop)]
const BAR_SHADOW_PX: f32 = 2.0;

#[cfg(x86_desktop)]
pub fn chat_backdrop() -> Option<RawElement> {
   let surfaces = surfaces()?;
   let mut root = bare_box()?;
   dress_box(&mut root, |style| {
      style.lengths(&style.at.size, crate::gpui::share_done(1.0))
   });
   layout::watch_bar(&mut root);
   if let Some(bar) = layout::bar() {
      let corner = [bar.left, bar.top];
      let size = [bar.wide, bar.tall + BAR_SHADOW_PX];
      lay_under(&mut root, corner, size, 0.0);
      if surfaces.chat >> 24 > 0
         && let Some(mut tint) = shield(argb_as_hsla(surfaces.chat), size, 0.0)
      {
         append_any(&mut root, &mut tint);
      }
      if layout::piece(ScreenPart::Chat).is_some_and(|piece| piece.pictured)
         && let Some(chat) = layout::rect_of(ScreenPart::Chat)
         && let Some(shown) = crate::picture::shown(Some(ScreenPart::Chat))
      {
         let [left, top, wide, tall] = shown
            .place([chat.wide, chat.tall])
            .unwrap_or([0.0, 0.0, chat.wide, chat.tall]);
         let place = [
            left + chat.left - bar.left,
            top + chat.top - bar.top,
            wide,
            tall,
         ];
         if let Some(mut picture) = image_within(
            &shown.url,
            shown.strength,
            size.map(gpui_px),
            place.map(gpui_px),
         ) {
            append_any(&mut root, &mut picture);
         }
      }
   }
   box_as_any(root)
}

#[cfg(x86_desktop)]
pub fn frame_color() -> Option<[f32; 4]> {
   surfaces().map(|surfaces| backing(surfaces.frame))
}

fn shield(color: [f32; 4], size: [f32; 2], round: f32) -> Option<RawElement> {
   let mut shield = bare_box()?;
   dress_box(&mut shield, |style| {
      style.set(style.at.position, ABSOLUTE);
      style.lengths(&[style.at.inset[0], style.at.inset[3]], gpui_px(0.0));
      style.length(style.at.size[0], gpui_px(size[0]));
      style.length(style.at.size[1], gpui_px(size[1]));
      style.lengths(&style.at.border.corners, gpui_px(round));
      style.plain_ground(color);
   });
   crate::modal::block_mouse(&mut shield);
   box_as_any(shield)
}

fn shape(div: &mut BareBox, part: ScreenPart) {
   let Some(piece) = layout::piece(part) else {
      return;
   };
   let Some(rect) = layout::rect_of(part) else {
      return;
   };
   let edge = if part == ScreenPart::Panel {
      PANEL_MARGIN
   } else {
      0.0
   };
   let [wide, tall] = [2.0f32.mul_add(-edge, rect.wide), rect.tall - edge];
   let round = piece
      .round
      .map(|round| limited(round, wide.min(tall) / 2.0));
   if layout::is_free(part) && part != ScreenPart::MessageBox {
      lay_under(
         div,
         [rect.left + edge, rect.top],
         [wide, tall],
         round.unwrap_or(0.0),
      );
   }
   if let Some(round) = round {
      dress_box(div, |style| {
         style.lengths(&style.at.border.corners, gpui_px(round))
      });
   }
   if piece.pictured
      && let Some(shown) = crate::picture::shown(Some(part))
      && let Some(mut picture) = {
         let size = [gpui_px(wide), gpui_px(tall)];
         match shown.place([wide, tall]) {
            Some(place) => image_within(&shown.url, shown.strength, size, place.map(gpui_px)),
            None => image_over(&shown.url, shown.strength, size, round.unwrap_or(0.0)),
         }
      }
   {
      append_any(div, &mut picture);
   }
}

fn put(style: &Style, rect: Option<Rect>, origin: [f32; 2]) {
   let rect = rect.unwrap_or(Rect {
      left: OUTSIDE,
      wide: 300.0,
      tall: 300.0,
      ..Rect::default()
   });
   let [top, right, bottom, left] = style.at.inset;
   style.set(style.at.position, ABSOLUTE);
   style.length(left, gpui_px(rect.left - origin[0]));
   style.length(top, gpui_px(rect.top - origin[1]));
   style.lengths(&[right, bottom], UNSET);
   for (side, px) in [rect.wide, rect.tall].into_iter().enumerate() {
      style.length(style.at.size[side], gpui_px(px));
      style.length(style.at.min_size[side], gpui_px(px));
      style.length(style.at.max_size[side], gpui_px(px));
   }
}

fn place_part(div: &mut BareBox, id: &[u8], solved: &Solved) {
   match id {
      b"title-bar" => {
         let rect = solved.rect(ScreenPart::TitleBar).unwrap_or(Rect {
            top: OUTSIDE,
            wide: layout::size_of_window()[0],
            ..Rect::default()
         });
         dress_box(div, |style| {
            let [top, _, bottom, left] = style.at.margin;
            style.length(top, gpui_px(rect.top));
            style.length(bottom, gpui_px(-rect.top));
            style.length(left, gpui_px(rect.left));
            style.lengths(
               &[style.at.min_size[0], style.at.max_size[0]],
               gpui_px(rect.wide),
            );
         });
      },
      PANEL => {
         if let Some(rect) = solved.rect(ScreenPart::Panel) {
            let wide = gpui_px(2.0f32.mul_add(-PANEL_MARGIN, rect.wide));
            dress_box(div, |style| {
               style.lengths(
                  &[style.at.size[0], style.at.min_size[0], style.at.max_size[0]],
                  wide,
               );
            });
         }
      },
      b"window-controls" => {
         let title = solved.rect(ScreenPart::TitleBar);
         let right = layout::size_of_window()[0];
         dress_box(div, |style| {
            let [top, side, ..] = style.at.margin;
            style.length(top, gpui_px(title.map_or(0.0, |title| title.top)));
            style.length(
               side,
               gpui_px(title.map_or(0.0, |title| right - title.right())),
            );
         });
      },
      b"rail" if solved.flat() => {
         if let Some(bar) = solved.rect(ScreenPart::Servers) {
            dress_box(div, |style| {
               style.length(style.at.max_size[1], gpui_px(bar.tall));
               style.set(style.at.overflow.x, CLIPS_OVERFLOW);
               style.set(style.at.overflow.y, CLIPS_OVERFLOW);
            });
         }
      },
      b"composer-area" => place_message(div, solved),
      b"member-list-aside" => {
         if let Some(rect) = layout::rect_of(ScreenPart::Members) {
            let round = layout::piece(ScreenPart::Members).and_then(|piece| piece.round);
            dress_box(div, |style| {
               if members_out() {
                  style.length(style.at.min_size[0], gpui_px(rect.wide));
               }
               if let Some(round) = round {
                  style.lengths(
                     &style.at.border.corners,
                     gpui_px(limited(round, rect.wide.min(rect.tall) / 2.0)),
                  );
               }
            });
         }
      },
      b"chat-pane" => {
         let docked_up = layout::piece(ScreenPart::MessageBox).is_some_and(|piece| {
            !piece.hidden
               && matches!(piece.place, ScreenPlace::Docked(dock) if dock.edge == Edge::Top)
         });
         if let Some(message) = solved.rect(ScreenPart::MessageBox).filter(|_| docked_up) {
            dress_box(div, |style| {
               style.length(style.at.padding[0], gpui_px(message.tall))
            });
         }
      },
      _ => {},
   }
}

fn members_origin(solved: &Solved) -> [f32; 2] {
   if let (Some([left, top]), Some(seen)) = (APPLIED.get(), layout::measured(ScreenPart::Members)) {
      return [seen.left - left, seen.top - top];
   }
   let chat = solved.rect(ScreenPart::Chat).unwrap_or(solved.middle);
   [chat.right(), chat.top + HEADER_HEIGHT]
}

fn place_message(div: &mut BareBox, solved: &Solved) {
   if layout::is_hidden(ScreenPart::MessageBox) {
      dress_box(div, |style| put(style, None, [0.0; 2]));
      return;
   }
   let (Some(rect), Some(pane)) = (
      solved.rect(ScreenPart::MessageBox),
      layout::measured(ScreenPart::Chat),
   ) else {
      return;
   };
   let flows = close(rect.bottom(), pane.bottom()) && !layout::is_free(ScreenPart::MessageBox);
   dress_box(div, |style| {
      if flows {
         style.length(style.at.margin[3], gpui_px(rect.left - pane.left));
      } else {
         let [top, right, bottom, left] = style.at.inset;
         style.set(style.at.position, ABSOLUTE);
         style.lengths(&[top, right], UNSET);
         style.length(left, gpui_px(rect.left - pane.left));
         style.length(bottom, gpui_px(pane.bottom() - rect.bottom()));
      }
      style.lengths(
         &[style.at.size[0], style.at.min_size[0], style.at.max_size[0]],
         gpui_px(rect.wide),
      );
   });
}

unsafe fn turn(root: *mut u8, servers: bool, channels: bool) {
   let Some(found) = FOUND.get() else { return };
   let Some(body) = (unsafe { children(root, found) })
      .last()
      .and_then(|&column| unsafe { children(column, found) }.last().copied())
   else {
      return;
   };
   let flat = FLAT.load(Ordering::Acquire);
   if flat != 0 {
      let way = if flat == AT_BOTTOM {
         COLUMN_REVERSE
      } else {
         COLUMN
      };
      unsafe { styled(root, found, |style| style.set(style.at.flex.direction, way)) };
      if let Some(bar) = unsafe { bar_style(root, found) } {
         bar.length(bar.at.size[0], crate::gpui::FULL_WIDTH);
         bar.length(bar.at.size[1], gpui_px(bar_height()));
         bar.float(bar.at.flex.shrink, 0.0);
      }
      if let Some(&column) = unsafe { children(root, found) }.last() {
         unsafe {
            styled(column, found, |style| {
               style.length(style.at.size[1], crate::gpui::FULL_WIDTH);
               style.length(style.at.size[0], crate::gpui::FULL_WIDTH);
               style.length(style.at.min_size[1], gpui_px(0.0));
               style.float(style.at.flex.shrink, 1.0);
            })
         };
      }
   } else if servers {
      unsafe {
         styled(root, found, |style| {
            style.set(style.at.flex.direction, ROW_REVERSE)
         })
      };
   }
   if channels {
      unsafe {
         styled(body, found, |style| {
            style.set(style.at.flex.direction, ROW_REVERSE)
         })
      };
   }
   let rail = rail_wide();
   for child in unsafe { children(body, found) } {
      let _ = unsafe {
         styled(child, found, |style| {
            put_panel(style, servers, channels, rail)
         })
      };
   }
}

fn put_panel(style: &Style, servers: bool, channels: bool, rail: f32) {
   if style.read(style.at.position) != ABSOLUTE {
      return;
   }
   let [_, right, bottom, left] = style.at.inset;
   if PANEL_ON_TOP.load(Ordering::Acquire) {
      style.length(bottom, style.read_length(right));
      style.length(
         style.at.size[1],
         gpui_px(HEADER_HEIGHT + height_of_panel() + 2.0 * PANEL_MARGIN),
      );
   }
   let reach = gpui_px(if !flat() && servers == channels {
      -rail
   } else {
      0.0
   });
   if channels {
      let unset = style.read_length(right);
      let full = crate::sidebar::last_width();
      let width = if servers && !flat() {
         full
      } else {
         full - rail
      };
      style.length(left, unset);
      style.length(right, reach);
      style.length(style.at.size[0], gpui_px(width));
   } else {
      style.length(left, reach);
   }
}

unsafe fn styled<T>(
   node: *mut u8,
   found: &BodyLayout,
   change: impl FnOnce(&Style) -> T,
) -> Option<T> {
   let held = unsafe {
      node
         .add(found.shared + found.style)
         .cast::<*mut u8>()
         .read()
   };
   if held.is_null() {
      return None;
   }
   Some(change(&Style::over(unsafe { held.add(found.shared) })?))
}

pub unsafe fn own_style(node: *mut u8, found: &BodyLayout, change: impl FnOnce(&Style)) {
   let held = unsafe {
      node
         .add(found.shared + found.style)
         .cast::<*const usize>()
         .read()
   };
   if !held.is_null() && unsafe { held.read() } == 1 {
      unsafe { styled(node, found, change) };
   }
}

unsafe fn bar_style(root: *mut u8, found: &BodyLayout) -> Option<Style> {
   let (start, count) = unsafe { slots(root, found) }?;
   if count < 2 {
      return None;
   }
   let view = unsafe { start.add(8).cast::<*mut u8>().read() };
   if view.is_null() || unsafe { start.cast::<u32>().read() } == ELEMENT {
      return None;
   }
   let held = unsafe { view.add(found.shared).cast::<*mut u8>().read() };
   if held.is_null() || !held.addr().is_multiple_of(align_of::<usize>()) {
      return None;
   }
   let style = Style::over(unsafe { held.add(found.shared) })?;
   let usual = usual_rail()?;
   px_of(style.read_length(style.at.size[0]))
      .is_some_and(|wide| {
         [usual, (usual * icons()).round()]
            .into_iter()
            .any(|known| close(wide, known))
      })
      .then_some(style)
}

unsafe fn children(node: *mut u8, found: &BodyLayout) -> Vec<*mut u8> {
   unsafe { child_nodes(node, found) }
      .into_iter()
      .map(|(_, child)| unsafe { child.read() })
      .collect()
}

pub unsafe fn child_nodes(node: *mut u8, found: &BodyLayout) -> Vec<(usize, *mut *mut u8)> {
   let Some((start, count)) = (unsafe { slots(node, found) }) else {
      return Vec::new();
   };
   (0..count)
      .filter_map(|at| {
         let child = unsafe { start.add(at * CHILD) };
         let kind = unsafe { child.cast::<u32>().read() };
         let place = unsafe { child.add(8) }.cast::<*mut u8>();
         (kind == ELEMENT && unsafe { !place.read().is_null() }).then_some((at, place))
      })
      .collect()
}

pub unsafe fn is_only_owner(node: *mut u8) -> bool {
   unsafe { node.cast::<[usize; 2]>().read() == [1, 1] }
}

pub unsafe fn bring_forward(node: *mut u8, found: &BodyLayout, to: usize, from: usize) {
   let Some((start, count)) = (unsafe { slots(node, found) }) else {
      return;
   };
   if to < from && from < count {
      let held = unsafe { std::slice::from_raw_parts_mut(start.cast::<[u64; CHILD / 8]>(), count) };
      held[to..].rotate_right(count - from);
   }
}

#[cfg(x86_desktop)]
pub unsafe fn floats(node: *mut u8, found: &BodyLayout) -> bool {
   unsafe {
      styled(node, found, |style| {
         style.read(style.at.position) == ABSOLUTE
      })
   }
   .unwrap_or(false)
}

pub unsafe fn slots(node: *mut u8, found: &BodyLayout) -> Option<(*mut u8, usize)> {
   let inner = unsafe { node.add(found.shared) };
   let room = unsafe { inner.add(found.room).cast::<usize>().read() };
   let (start, count) = if room > 1 {
      unsafe {
         (
            inner.add(found.children).cast::<*mut u8>().read(),
            inner.add(found.count).cast::<usize>().read(),
         )
      }
   } else {
      (unsafe { inner.add(found.children) }, room)
   };
   (!start.is_null() && count <= MOST_CHILDREN).then_some((start, count))
}

#[cfg(test)]
mod tests {
   use super::*;

   fn named(name: &str) -> [u8; 24] {
      let mut held = [0; 24];
      held[0] = name.len() as u8;
      held[1..=name.len()].copy_from_slice(name.as_bytes());
      held
   }

   #[test]
   fn only_the_three_buttons_are_known() {
      assert_eq!(is_button(named("icons/Clyde.svg")), Some(0));
      assert_eq!(is_button(named("icons/CirclePlus.svg")), Some(1));
      assert_eq!(is_button(named("icons/Compass.svg")), Some(2));
      assert_eq!(is_button(named("icons/Folder.svg")), None);
      assert_eq!(is_button([0; 24]), None);
      assert_eq!(is_button([0xFF; 24]), None);
   }

   #[test]
   fn both_colors_of_a_tile_become_clear() {
      let some = f32::from_bits(1);
      let mut tile = [some, 0.6, 0.1, 0.6, 0.2, 0.6, 0.9, 0.6, 1.0];
      clear_tile(&mut tile);
      assert_eq!(tile[1..], [0.6, 0.1, 0.6, 0.0, 0.6, 0.9, 0.6, 0.0]);
      for odd in [[0.0; 9], [some, 0.6, 0.1, 0.6, 7.0, 0.6, 0.9, 0.6, 1.0]] {
         let mut same = odd;
         clear_tile(&mut same);
         assert_eq!(same, odd);
      }
   }
}
