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
   gpui::{
      RawDiv,
      RawElement,
      Style,
      W_FULL,
      argb_to_hsla,
      color_behind,
      div_any,
      gpui_px,
      image_behind,
      image_over,
      image_within,
      push_any,
      raw_div,
      share_done,
      style_div,
   },
   layout::{
      self,
      Rect,
      Scene,
      Solved,
      Usual,
   },
   switches::locked,
};

struct Seen {
   place: usize,
   part:  Part,
   style: *mut u8,
}

struct Watched {
   seen: Vec<Seen>,
}

type RailFn = unsafe extern "C" fn() -> f32;
type DivNewFn = unsafe extern "C" fn(*mut RawDiv, *const c_void) -> *mut RawDiv;
type RowFn = unsafe extern "C" fn(*mut u8, *const c_void, *const c_void) -> *mut u8;

const IN_ROW: u8 = 0;
const AUTO: u64 = 0xFFFF_FFFF;
const ROW_REVERSE: u8 = 2;
const COLUMN: u8 = 1;
const COLUMN_REVERSE: u8 = 3;
const AT_BOTTOM: u8 = 1;
const AT_TOP: u8 = 2;
const ICON_PX: f32 = 40.0;
const FOLDER_ROUND: f32 = 16.0;
const BAR_PARTS: u8 = 2;
const SCROLLBAR_PX: f32 = 24.0;
const ROOMY_PX: f32 = 24000.0;
const TILE_PX: f32 = 72.0;
const AROUND_FOLDER: f32 = 8.0;
const ALIGN_CENTER: u8 = 4;
const FOLDER_PX: f32 = 48.0;
const ICON_NAME: usize = 0xc0;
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
const LIST_SOURCE: &[u8] = b"rail.rs";
const DRAG_SOURCE: &[u8] = b"tile_view.rs";
const SCROLLER_SOURCE: &[u8] = b"scroller.rs";
const FOLDER_SOURCE: &[u8] = b"items.rs";
const OVERFLOW_HIDDEN: u8 = 1;
const LONGEST_PATH: usize = 400;
const JUMP_MARK: &[u8] = b"rail_unread.rs";
const ABSOLUTE: u8 = 1;
pub const ELEMENT: u32 = 0;
pub const CHILD: usize = 0x20;
const MOST_CHILDREN: usize = 32;
const WORKSPACE: &[u8] = b"workspace";
const PANEL: &[u8] = b"user-panels-host";
const PANEL_MARGIN: f32 = 8.0;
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
   static PAGE_OPEN: Cell<bool> = const { Cell::new(false) };
   static MEMBERS_OUT: Cell<bool> = const { Cell::new(false) };
   static APPLIED: Cell<Option<[f32; 2]>> = const { Cell::new(None) };
   static ZONE_PARTS: RefCell<Option<Vec<*mut u8>>> = const { RefCell::new(None) };
   static DRAWING_BAR: Cell<bool> = const { Cell::new(false) };
   static SPARE: RefCell<Vec<Seen>> = const { RefCell::new(Vec::new()) };
   static WATCHED: Cell<Option<Watched>> = const { Cell::new(None) };
   static SIZES: RefCell<Vec<(usize, [f32; 2])>> = const { RefCell::new(Vec::new()) };
   static BAR_PART: Cell<u8> = const { Cell::new(0) };
   static WATCHING: Cell<bool> = const { Cell::new(false) };
   static AFTER_TILE: Cell<bool> = const { Cell::new(false) };
   static KNOWN: RefCell<Vec<(usize, Part)>> = const { RefCell::new(Vec::new()) };
}

type PageFn =
   unsafe extern "C" fn(*mut u8, usize, usize, usize, usize, usize, usize, usize) -> *mut u8;

static PAGE: OnceLock<PageFn> = OnceLock::new();
static ROW: OnceLock<RowFn> = OnceLock::new();
static PICTURE: Mutex<Option<Picture>> = Mutex::new(None);
static RAIL: OnceLock<RailFn> = OnceLock::new();
static FOUND: OnceLock<BodyLayout> = OnceLock::new();
static DIV_NEW: OnceLock<DivNewFn> = OnceLock::new();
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
static PANEL_HEIGHT: AtomicU32 = AtomicU32::new(USUAL_PANEL_HEIGHT.to_bits());
static WINDOW_WIDTH: AtomicU32 = AtomicU32::new(0);
static WINDOW_HEIGHT: AtomicU32 = AtomicU32::new(0);
static BODY_HEIGHT: AtomicU32 = AtomicU32::new(0);
static SURFACES: Mutex<Option<Surfaces>> = Mutex::new(None);

pub fn install(image: &Image<'static>, ix: &crate::located::LazyMap<'_>) {
   install_bars(image, ix);
   install_members(image, ix);
   install_icons(image, ix);
   install_zones(image, ix);
   #[cfg(all(windows, x86_desktop))]
   tips::install(image, ix);
   install_page(image, ix);
}

fn install_page(image: &Image<'static>, ix: &crate::located::LazyMap<'_>) {
   let page = match crate::located::PAGE.get(ix) {
      Ok(page) => page,
      Err(err) => {
         log::warn!("arrange: {err}, the member list can't leave the chat");
         return;
      },
   };
   if let Some(original) = unsafe {
      crate::hook_sret::<PageFn>(
         image,
         page,
         page_detour as *const () as usize,
         "arrange page",
      )
   } {
      let _ = PAGE.set(original);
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
      return unsafe { PAGE.wait()(out, a1, a2, a3, a4, a5, a6, a7) };
   }
   CLIPS.with_borrow_mut(Vec::clear);
   MEMBERS_OUT.set(members_out());
   MEMBERS_DRAWN.set(false);
   MEMBERS_STYLE.set(None);
   PAGE_OPEN.set(true);
   let built = unsafe { PAGE.wait()(out, a1, a2, a3, a4, a5, a6, a7) };
   PAGE_OPEN.set(false);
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
   PAGE.get().is_some() && layout::solved().is_some() && layout::is_moved(ScreenPart::Members)
}

fn install_members(image: &Image<'static>, ix: &crate::located::LazyMap<'_>) {
   let found = match crate::located::SIDE_PANEL.get(ix) {
      Ok(found) => found,
      Err(err) => {
         log::warn!("arrange: {err}, the member list stays where Discord puts it");
         return;
      },
   };
   let _ = SIDE.set(found);
   if let Some(original) = unsafe {
      crate::hook_sret::<DivNewFn>(
         image,
         found.div_new,
         div_detour as *const () as usize,
         "arrange members",
      )
   } {
      let _ = DIV_NEW.set(original);
   }
}

unsafe extern "C" fn div_detour(out: *mut RawDiv, place: *const c_void) -> *mut RawDiv {
   let new = *DIV_NEW.wait();
   let built = unsafe { new(out, place) };
   if !built.is_null() && !place.is_null() {
      size_part(unsafe { &mut *built }, place);
      ZONE_PARTS.with_borrow_mut(|parts| {
         if let Some(parts) = parts {
            style_div(unsafe { &mut *built }, |style| parts.push(style.start()));
         }
      });
      if PAGE_OPEN.get() && source_of(place).ends_with(PAGE_SOURCES[0]) && is_page(source_of(place))
      {
         PAGE_OPEN.set(false);
         shape(unsafe { &mut *built }, ScreenPart::Chat);
      }
      if MEMBERS_OUT.get() && is_page(source_of(place)) {
         style_div(unsafe { &mut *built }, |style| {
            CLIPS.with_borrow_mut(|clips| clips.push((style.start(), false)))
         });
      }
   }
   if DRAWING_BAR.get() && !WATCHING.get() && !built.is_null() {
      shape_list(unsafe { &mut *built }, place);
   }
   if own_bar() && is_jump_mark(place) && !built.is_null() {
      style_div(unsafe { &mut *built }, |style| {
         style.lengths(&style.at.max_size, gpui_px(0.0));
         style.set(style.at.overflow.x, OVERFLOW_HIDDEN);
         style.set(style.at.overflow.y, OVERFLOW_HIDDEN);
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
         style_div(built, |style| MEMBERS_STYLE.set(Some(style.start())));
      }
   }
   let left = MEMBERS_LEFT.load(Ordering::Relaxed);
   let gap = half_gap();
   style_div(unsafe { &mut *built }, |style| {
      if place.addr() == side.panel {
         if left {
            style.length(style.at.inset[3], gpui_px(0.0));
         }
         if gap > 0.0 {
            style.lengths(&style.at.padding, gpui_px(gap));
         }
      } else if left {
         style.set(style.at.flex.direction, ROW_REVERSE);
      }
   });
   built
}

type ZoneFn = unsafe extern "C" fn(*mut u8, usize, u32, usize, f32, f32, usize, usize) -> *mut u8;

static ZONE: OnceLock<ZoneFn> = OnceLock::new();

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
   let outer = ZONE_PARTS.replace(own_bar().then(Vec::new));
   let built = unsafe { ZONE.wait()(out, rail, side, target, top, tall, click, cx) };
   if let Some(parts) = ZONE_PARTS.replace(outer) {
      let mut parts = parts.into_iter().filter_map(Style::over);
      if let Some(zone) = parts.next() {
         let start = shape_zone(&zone, top, tall);
         for mark in parts {
            if top < 0.0
               && px_of(mark.read_length(mark.at.size[1]))
                  .is_some_and(|thick| thick < ICON_PX / 4.0)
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
   let icon = (ICON_PX * icons()).round();
   let gap = spacing();
   let usual = ServerBar::default().spacing;
   let edge = |at: f32| {
      if at < 0.0 {
         at * ((gap + usual) / (2.0 * usual)).max(0.5)
      } else if at > ICON_PX {
         icon + (at - ICON_PX) * gap / usual
      } else {
         at * icon / ICON_PX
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
      zone.length(zone.at.size[0], gpui_px(bar_px()));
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

fn shape_list(div: &mut RawDiv, place: *const c_void) {
   let file = source_of(place);
   let wide = gpui_px(bar_wide() + SCROLLBAR_PX);
   if flat() && file.ends_with(SCROLLER_SOURCE) {
      style_div(div, |style| style.length(style.at.min_size[0], wide));
   }
   if !file.ends_with(LIST_SOURCE) {
      return;
   }
   let part = BAR_PART.replace(BAR_PART.get() + 1);
   if part == 0 {
      crate::server_list::track_end(div);
   }
   style_div(div, |style| {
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

fn is_page(file: &[u8]) -> bool {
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

fn fit(div: &mut RawDiv, id: &[u8]) {
   if let Some(part) = layout::part_of_id(id) {
      layout::watch_part(div, part);
   }
   match id {
      b"side-panel-members" => {
         MEMBERS_DRAWN.set(true);
         if members_out() {
            style_div(div, |style| {
               CLIPS.with_borrow_mut(|clips| clips.push((style.start(), true)))
            });
         }
      },
      b"app-body" => layout::watch_body(div),
      b"friends-main" | b"forum-page" => layout::forget(ScreenPart::MessageBox),
      WORKSPACE => layout::watch_window(div),
      _ => {},
   }
   if let Some(solved) = layout::solved() {
      place_part(div, id, &solved);
   }
   if let Some(part) = picture_part(id) {
      shape(div, part);
   }
}

pub fn dress(div: &mut RawDiv, id: &[u8]) {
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
      style_div(div, |style| {
         style.length(style.at.min_size[0], crate::gpui::W_FULL)
      });
      return;
   }
   if id == b"rail-nav" {
      dress_rail(div);
      return;
   }
   if id != PANEL {
      paint(div, id);
      make_room(div, id);
      return;
   }
   if layout::solved().is_some() {
      return;
   }
   let room = panel_width();
   if apart() && room > 0.0 {
      style_div(div, |style| {
         style.length(style.at.max_size[0], gpui_px(room))
      });
   } else if second_bar() > 0.0 && room > 0.0 {
      style_div(div, |style| {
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

#[cfg(all(windows, x86_desktop))]
pub fn rail_wide() -> f32 {
   RAIL.get().map_or(0.0, |rail| unsafe { rail() })
}

#[cfg(all(windows, x86_desktop))]
pub fn under_list() -> f32 {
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
      return bar_px();
   }
   unsafe { RAIL.wait()() }
}

pub fn own_bar() -> bool {
   OWN.load(Ordering::Acquire) || flat()
}

pub fn bar_wide() -> f32 {
   if flat() { window_width() } else { bar_px() }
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

pub fn bar_px() -> f32 {
   if let Some(bar) = layout::solved().and_then(|solved| solved.rect(ScreenPart::Servers))
      && bar.wide > bar.tall
   {
      return bar.tall;
   }
   usual_bar_px()
}

fn usual_bar_px() -> f32 {
   ICON_PX.mul_add(icons(), AROUND_ICON).round()
}

pub fn server_bar() -> ServerBar {
   locked(&BAR).unwrap_or_default()
}

pub fn bar_place() -> Edge {
   let Some(bar) = layout::solved().and_then(|solved| solved.rect(ScreenPart::Servers)) else {
      return server_bar().place;
   };
   let window = layout::window_size();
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
   let icons = if own && ICON_BUILD.get().is_some() {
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
   crate::accessories::invalidate_discord_windows();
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

pub fn watch_entry<T>(draw: impl FnOnce() -> T) -> (T, Entry) {
   let outer = WATCHED.replace(Some(Watched { seen: SPARE.take() }));
   let inside = WATCHING.replace(true);
   let drawn = draw();
   WATCHING.set(inside);
   let mut seen = WATCHED
      .replace(outer)
      .map_or_else(Vec::new, |watched| watched.seen);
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
               style.length(style.at.size[0], gpui_px(bar_px()))
            },
            (Some(wide), None) if folder => {
               style.length(style.at.size[0], gpui_px((wide * icons()).round()))
            },
            (None, None) if folder && style.read(style.at.flex.direction) == COLUMN => {
               let grown = (ICON_PX * icons()).round() - ICON_PX;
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
      let icon = (ICON_PX * icons()).round();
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
               style.set(style.at.flex.align, ALIGN_CENTER);
            } else {
               let closer = gpui_px(icon + spacing() - TILE_PX);
               style.lengths(&style.at.flex.gap, closer);
               style.length(style.at.margin[1], closer);
               style.length(style.at.inset[0], gpui_px((ICON_PX - icon) / 2.0));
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

type BuildMenuFn = unsafe extern "C" fn(*mut u8, *mut u8) -> *mut u8;

static ICON_BUILD: OnceLock<(BuildMenuFn, usize)> = OnceLock::new();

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
   let (build, size) = *ICON_BUILD.wait();
   let bare = crate::mana_theme::bare_buttons();
   if bare.contains(&true) && size >= ICON_SHAPE + size_of::<[u8; 9]>() {
      unsafe {
         let shape = icon.add(ICON_SHAPE).cast::<[u8; 9]>().read();
         if shape[4..8] == RAIL_SHAPE
            && is_button(icon.add(ICON_NAME).cast::<[u8; 24]>().read()).is_some_and(|at| bare[at])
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
      if shape[4..8] == RAIL_SHAPE && (ICON_PX..=FOLDER_PX).contains(&side) {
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
   unsafe { build(out, icon) }
}

#[cfg(all(windows, x86_desktop))]
mod tips {
   use std::{
      ptr,
      sync::{
         OnceLock,
         atomic::Ordering,
      },
   };

   use phoenix_hook::{
      image::Image,
      x86::read_memory,
   };
   use phoenix_runtime::{
      Edge,
      ScreenPart,
   };

   use super::{
      HEADER_HEIGHT,
      WINDOW_HEIGHT,
      bar_place,
      bar_px,
      flat,
      layout,
   };

   const TIP_SHOWN_AT: [usize; 2] = [0x138, 0x140];
   const TIP_MOVED_AT: [usize; 2] = [0x30, 0x20];
   const TIP_SHAPE: usize = 0xba;
   const TIP_REACH: usize = 0x1000;
   const TIP_LEFT: u8 = 2;
   const TIP_ABOVE: u8 = 0;
   const TIP_BELOW: u8 = 1;
   const TIP_RIGHT: u8 = 3;

   type TipsFn = unsafe extern "C" fn(*const usize, usize, usize, usize) -> usize;

   static TIP_SHOWN: OnceLock<TipsFn> = OnceLock::new();
   static TIP_MOVED: OnceLock<TipsFn> = OnceLock::new();

   unsafe extern "C" fn tip_shown(
      asked: *const usize,
      layer: usize,
      kind: usize,
      cx: usize,
   ) -> usize {
      if flat() {
         unsafe { turn_tip(asked, TIP_SHOWN_AT, Some(TIP_SHAPE)) };
      }
      unsafe { TIP_SHOWN.wait()(asked, layer, kind, cx) }
   }

   unsafe extern "C" fn tip_moved(
      asked: *const usize,
      layer: usize,
      kind: usize,
      cx: usize,
   ) -> usize {
      if flat() {
         unsafe { turn_tip(asked, TIP_MOVED_AT, None) };
      }
      unsafe { TIP_MOVED.wait()(asked, layer, kind, cx) }
   }

   fn held_bytes<const N: usize>(at: usize) -> Option<[u8; N]> {
      read_memory(at, N)?.try_into().ok()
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
         layout::window_size()[1].max(f32::from_bits(WINDOW_HEIGHT.load(Ordering::Acquire)));
      let [first, last] = layout::solved()
         .and_then(|solved| solved.rect(ScreenPart::Servers))
         .map_or_else(
            || {
               if place == Edge::Top {
                  [0.0, bar_px() + HEADER_HEIGHT]
               } else {
                  [window - bar_px(), window]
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

   pub fn install(image: &Image<'static>, ix: &crate::located::LazyMap<'_>) {
      let found = match crate::located::RAIL_TIPS.get(ix) {
         Ok(found) => found,
         Err(err) => {
            log::warn!("arrange: {err}, server names open beside the icon");
            return;
         },
      };
      for (at, detour, held, name) in [
         (
            found.shown,
            tip_shown as TipsFn,
            &TIP_SHOWN,
            "server names shown",
         ),
         (
            found.moved,
            tip_moved as TipsFn,
            &TIP_MOVED,
            "server names moved",
         ),
      ] {
         if let Some(original) =
            unsafe { crate::hook::<TipsFn>(image, at, detour as *const () as usize, name) }
         {
            let _ = held.set(original);
         }
      }
   }
}

fn install_zones(image: &Image<'static>, ix: &crate::located::LazyMap<'_>) {
   let zone = match crate::located::RAIL_ZONE.get(ix) {
      Ok(zone) => zone,
      Err(err) => {
         log::warn!("arrange: {err}, servers are dropped above and below an icon");
         return;
      },
   };
   if let Some(original) = unsafe {
      crate::hook_sret::<ZoneFn>(
         image,
         zone,
         zone_detour as *const () as usize,
         "server list drop zones",
      )
   } {
      let _ = ZONE.set(original);
   }
}

fn install_icons(image: &Image<'static>, ix: &crate::located::LazyMap<'_>) {
   let found = match crate::located::BLOB_MASK.get(ix) {
      Ok(found) => found,
      Err(err) => {
         log::warn!("arrange: {err}, server icons keep their size and shape");
         return;
      },
   };
   if let Some(build) = unsafe {
      crate::hook_sret::<BuildMenuFn>(
         image,
         found.build,
         icon_detour as *const () as usize,
         "server icon shape",
      )
   } {
      let _ = ICON_BUILD.set((build, found.size));
   }
}

fn size_part(div: &mut RawDiv, place: *const c_void) {
   let mut watched = WATCHED.take();
   if watched.is_none() && !own_bar() {
      return;
   }
   let known = SIZES.with_borrow(|sizes| {
      sizes
         .iter()
         .find(|(known, _)| *known == place.addr())
         .map(|(_, size)| *size)
   });
   if watched.is_none() {
      if known.is_none()
         && AFTER_TILE.get()
         && (source_of(place).ends_with(FOLDER_SOURCE) || source_of(place).ends_with(DRAG_SOURCE))
      {
         style_div(div, |style| {
            let icon = (ICON_PX * icons()).round();
            if flat() {
               style.length(style.at.max_size[0], gpui_px(icon + spacing()));
            } else {
               style.length(style.at.min_size[1], gpui_px(icon));
               style.length(style.at.max_size[1], gpui_px(icon));
            }
         });
      }
      if known.is_none() {
         return;
      }
   }
   let wide = known.is_some_and(|[wide, tall]| wide > tall);
   style_div(div, |style| {
      if let Some(size) = known
         && own_bar()
      {
         for (side, px) in size.into_iter().enumerate() {
            let px = if wide && side == 0 {
               gpui_px(if flat() {
                  (ICON_PX * icons()).round() + spacing()
               } else {
                  bar_px()
               })
            } else {
               gpui_px((px * icons()).round())
            };
            style.length(style.at.min_size[side], px);
            style.length(style.at.max_size[side], px);
         }
      }
      if let Some(watched) = &mut watched {
         watched.seen.push(Seen {
            place: place.addr(),
            part:  part_of(place),
            style: style.start(),
         });
      }
   });
   if watched.is_none() {
      if !wide {
         crate::server_list::mark_loose(div);
      }
      AFTER_TILE.set(true);
   }
   WATCHED.set(watched);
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
   let known = KNOWN.with_borrow(|known| {
      known
         .iter()
         .find(|(at, _)| *at == place.addr())
         .map(|(_, part)| *part)
   });
   known.unwrap_or_else(|| {
      let file = source_of(place);
      let part = if file.ends_with(TILE_SOURCE) {
         Part::Tile
      } else if file.ends_with(LIST_SOURCE) {
         Part::List
      } else if file.ends_with(FOLDER_SOURCE) {
         Part::Folder
      } else {
         Part::Other
      };
      KNOWN.with_borrow_mut(|known| known.push((place.addr(), part)));
      part
   })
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

fn dress_window(div: &mut RawDiv) {
   let frame = locked(&SURFACES)
      .map(|surfaces| surfaces.frame)
      .filter(|frame| *frame != 0);
   let picture = crate::picture::shown(None).and_then(|shown| {
      match shown.window_place() {
         Some(place) => {
            image_within(
               &shown.url,
               shown.strength,
               [W_FULL; 2],
               place.map(share_done),
            )
         },
         None => image_behind(&shown.url, shown.strength),
      }
   });
   if let Some(frame) = frame
      && let Some(mut behind) = color_behind(argb_to_hsla(frame | SOLID), [0.0; 4], 0.0)
   {
      push_any(div, &mut behind);
   }
   if let Some(mut picture) = picture {
      push_any(div, &mut picture);
      if let Some(frame) = frame.filter(|frame| frame & SOLID != 0)
         && let Some(mut tint) = color_behind(argb_to_hsla(frame), [0.0; 4], 0.0)
      {
         push_any(div, &mut tint);
      }
   }
}

fn panel_width() -> f32 {
   let rail = if apart() {
      RAIL.get().map_or(0.0, |rail| unsafe { rail() })
   } else {
      0.0
   };
   crate::sidebar::last_width() + second_bar() - rail - 2.0 * PANEL_MARGIN
}

fn panel_height() -> f32 {
   if let Some(panel) = layout::solved().and_then(|_| layout::measured(ScreenPart::Panel)) {
      return panel.tall;
   }
   f32::from_bits(PANEL_HEIGHT.load(Ordering::Acquire))
}

fn list_reserve() -> f32 {
   panel_height() - PANEL_MARGIN
}

fn past_panel() -> f32 {
   panel_height() + 0.75 * PANEL_MARGIN - list_reserve()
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
      WINDOW_HEIGHT.store(tall.to_bits(), Ordering::Release);
      remember(&WINDOW_WIDTH, wide);
   }
   if close(wide, DIVIDER_WIDTH)
      && top < HEADER_HEIGHT
      && close(
         top + tall,
         f32::from_bits(WINDOW_HEIGHT.load(Ordering::Acquire)),
      )
   {
      remember(&BODY_HEIGHT, tall);
   }
   if behavior == BLOCKS_MOUSE
      && close(wide, panel_width())
      && tall < MOST_PANEL_HEIGHT
      && let Some(tall) = whole_panel(bounds)
   {
      remember(&PANEL_HEIGHT, tall);
   }
}

fn remember(held: &AtomicU32, tall: f32) {
   static REDRAWS: Mutex<layout::Redraws> = Mutex::new(layout::Redraws::new());
   let before = f32::from_bits(held.swap(tall.to_bits(), Ordering::AcqRel));
   if !close(before, tall) && locked(&REDRAWS).allow(Instant::now()) {
      crate::accessories::invalidate_discord_windows();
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
   header + panel_height() + 1.5 * PANEL_MARGIN + gap
}

fn make_room(div: &mut RawDiv, id: &[u8]) {
   if let Some(solved) = layout::solved() {
      if id != b"channels" {
         return;
      }
      let covered = covers(&solved, ScreenPart::Channels);
      let gap = half_gap();
      style_div(div, |style| {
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
   if !under_panel() || (id != b"channels" && (!rail || apart())) {
      return;
   }
   let gap = half_gap();
   style_div(div, |style| {
      let [top, _, bottom, _] = style.at.margin;
      style.length(top, gpui_px(lowered_by(rail, gap)));
      if !rail {
         style.length(bottom, gpui_px(gap - list_reserve()));
      }
   });
}

fn dress_rail(div: &mut RawDiv) {
   let gap = half_gap();
   let (top, below) = if under_panel() && !apart() {
      (lowered_by(true, gap), -list_reserve())
   } else if apart() || gap == 0.0 {
      (gap, -list_reserve())
   } else {
      (gap, past_panel())
   };
   let surfaces = *locked(&SURFACES);
   let tall = layout::solved()
      .and_then(|solved| solved.rect(ScreenPart::Servers))
      .map_or_else(
         || f32::from_bits(BODY_HEIGHT.load(Ordering::Acquire)),
         |bar| bar.tall,
      );
   let longer = apart() && tall > 0.0;
   let end = if longer { gap } else { below + gap };
   if let Some(surfaces) = surfaces
      && surfaces.servers >> 24 > 0
      && let Some(mut behind) = color_behind(
         argb_to_hsla(surfaces.servers),
         [top, gap, end, gap],
         limited(surfaces.round, MOST_ROUND),
      )
   {
      push_any(div, &mut behind);
   }
   style_div(div, |style| {
      if longer {
         style.length(style.at.min_size[1], gpui_px(tall));
      }
      let padding = if longer {
         2.0 * gap
      } else if under_panel() {
         top + end + gap
      } else if gap > 0.0 {
         end + gap
      } else {
         return;
      };
      style.length(style.at.padding[2], gpui_px(padding.max(0.0)));
   });
}

fn paint_page(div: &mut RawDiv, color: u32, gap: f32, round: f32) {
   if color >> 24 > 0
      && let Some(mut behind) =
         color_behind(argb_to_hsla(color), [gap; 4], limited(round, MOST_ROUND))
   {
      push_any(div, &mut behind);
   }
}

fn paint(div: &mut RawDiv, id: &[u8]) {
   if !matches!(
      id,
      b"rail"
         | b"channels"
         | b"chat-pane"
         | b"member-list-aside"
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
         style_div(div, |style| {
            let [top, _, bottom, _] = style.at.margin;
            style.lengths(&[top, bottom], gpui_px(gap));
         });
         return;
      },
      b"channels" => surfaces.channels,
      b"chat-pane" => surfaces.chat,
      b"member-list-aside" => surfaces.members,
      b"forum-page" | b"friends-main" => {
         paint_page(div, surfaces.chat, gap, surfaces.round);
         return;
      },
      b"profile-popout" if surfaces.profile == 0 => return,
      b"profile-popout" => {
         style_div(div, |style| {
            style.solid_background(argb_to_hsla(crate::gpui_theme::card_mark(surfaces.profile)))
         });
         return;
      },
      _ => return,
   };
   let round = limited(surfaces.round, MOST_ROUND);
   let longer = id == b"channels" && gap > 0.0 && under_panel();
   if longer
      && color >> 24 > 0
      && let Some(mut behind) =
         color_behind(argb_to_hsla(color), [0.0, 0.0, list_reserve(), 0.0], round)
   {
      push_any(div, &mut behind);
   }
   style_div(div, |style| {
      if color >> 24 > 0 && !longer {
         style.solid_background(argb_to_hsla(color));
      }
      if round > 0.0 {
         style.lengths(&style.at.border.corners, gpui_px(round));
      }
      if gap > 0.0 && (id != b"member-list-aside" || SIDE.get().is_none()) {
         style.lengths(&style.at.margin, gpui_px(gap));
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

fn install_bars(image: &Image<'static>, ix: &crate::located::LazyMap<'_>) {
   let found = match crate::located::BODY_LAYOUT.get(ix) {
      Ok(found) => found,
      Err(err) => {
         log::warn!("arrange: {err}, the bars stay where Discord puts them");
         return;
      },
   };
   let _ = FOUND.set(found);
   if let Some(original) = unsafe {
      crate::hook::<RowFn>(
         image,
         found.func,
         row_detour as *const () as usize,
         "arrange",
      )
   } {
      let _ = ROW.set(original);
      log::info!("arrange: hooked the window row @ {:#x}", found.func);
   }
   let rail = match crate::located::CHANNEL_SIDEBAR.get(ix) {
      Ok(sidebar) => sidebar.rail,
      Err(err) => {
         log::warn!("arrange: {err}, your panel stays where Discord puts it");
         return;
      },
   };
   let usual = unsafe {
      crate::hook::<RailFn>(
         image,
         rail,
         rail_detour as *const () as usize,
         "server bar width",
      )
   };
   let _ = RAIL.set(usual.unwrap_or_else(|| unsafe { std::mem::transmute::<usize, RailFn>(rail) }));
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
      crate::accessories::invalidate_discord_windows();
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
      crate::accessories::invalidate_discord_windows();
   }
}

unsafe extern "C" fn row_detour(root: *mut u8, slots: *const c_void, cx: *const c_void) -> *mut u8 {
   #[cfg(all(windows, x86_desktop))]
   crate::redraw::capture_listed(crate::redraw::Target::WindowRow);
   let row = *ROW.wait();
   let built = unsafe { row(root, slots, cx) };
   if !built.is_null() {
      let free = panic::catch_unwind(AssertUnwindSafe(|| unsafe { rearrange(built) }));
      if free.unwrap_or(false) {
         #[cfg(all(windows, x86_desktop))]
         crate::folders::make_room(None);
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
         crate::folders::make_room(None);
      }
   }
   built
}

#[cfg(all(windows, x86_desktop))]
pub fn redraw_row() {
   crate::redraw::invalidate_or_fallback(&[crate::redraw::Target::WindowRow]);
}

#[cfg(all(windows, x86_desktop))]
unsafe fn widen(root: *mut u8, plain: bool) {
   let found = FOUND.get().filter(|_| plain);
   let slot = found.and_then(|found| Some((found, unsafe { bar_style(root, found) }?)));
   let rail = rail_wide();
   let room = crate::folders::make_room(slot.as_ref().map(|_| rail));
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
   let usual = RAIL.get().map_or(0.0, |rail| unsafe { rail() });
   if flat() { usual } else { usual_bar_px() }
}

fn live_window() -> [f32; 2] {
   let measured = layout::window_size();
   #[cfg(windows)]
   if let Some(live) = crate::system::client_size()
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
   if window[0] < 1.0 || RAIL.get().is_none() {
      return None;
   }
   let usual = unsafe { RAIL.get()?() };
   let mut present = [true; ScreenPart::ALL.len()];
   present[ScreenPart::Channels as usize] = channels;
   present[ScreenPart::Members as usize] = layout::members_shown() && PAGE.get().is_some();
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

fn picture_part(id: &[u8]) -> Option<ScreenPart> {
   Some(match id {
      b"rail" => ScreenPart::Servers,
      b"sidebar-nav" => ScreenPart::Channels,
      PANEL => ScreenPart::Panel,
      b"title-bar" => ScreenPart::TitleBar,
      b"composer-area" => ScreenPart::MessageBox,
      _ => return None,
   })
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
      return argb_to_hsla(frame & !SOLID | NEARLY_SOLID);
   }
   let [hue, saturation, lightness, _] =
      crate::mana_theme::color_to_hsla(crate::mana_theme::velacord_palette().raised_back, None);
   [hue, saturation, lightness, 254.0 / 255.0]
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

fn lay_under(div: &mut RawDiv, corner: [f32; 2], size: [f32; 2], round: f32) {
   let frame = surfaces().map_or(0, |surfaces| surfaces.frame);
   if let Some(mut behind) = shield(backing(frame), size, round) {
      push_any(div, &mut behind);
   }
   let Some(shown) = crate::picture::shown(None) else {
      return;
   };
   let place = window_behind(corner, layout::window_size(), shown.window_place());
   if let Some(mut picture) = image_within(
      &shown.url,
      shown.strength,
      size.map(gpui_px),
      place.map(gpui_px),
   ) {
      push_any(div, &mut picture);
   }
   if frame & SOLID != 0
      && let Some(mut tint) = shield(argb_to_hsla(frame), size, round)
   {
      push_any(div, &mut tint);
   }
}

#[cfg(x86_desktop)]
const BAR_SHADOW_PX: f32 = 2.0;

#[cfg(x86_desktop)]
pub fn chat_backdrop() -> Option<RawElement> {
   let surfaces = surfaces()?;
   let mut root = raw_div()?;
   style_div(&mut root, |style| {
      style.lengths(&style.at.size, crate::gpui::share_done(1.0))
   });
   layout::watch_bar(&mut root);
   if let Some(bar) = layout::bar() {
      let corner = [bar.left, bar.top];
      let size = [bar.wide, bar.tall + BAR_SHADOW_PX];
      lay_under(&mut root, corner, size, 0.0);
      if surfaces.chat >> 24 > 0
         && let Some(mut tint) = shield(argb_to_hsla(surfaces.chat), size, 0.0)
      {
         push_any(&mut root, &mut tint);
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
            push_any(&mut root, &mut picture);
         }
      }
   }
   div_any(root)
}

#[cfg(x86_desktop)]
pub fn frame_color() -> Option<[f32; 4]> {
   surfaces().map(|surfaces| backing(surfaces.frame))
}

fn shield(color: [f32; 4], size: [f32; 2], round: f32) -> Option<RawElement> {
   let mut shield = raw_div()?;
   style_div(&mut shield, |style| {
      style.set(style.at.position, ABSOLUTE);
      style.lengths(&[style.at.inset[0], style.at.inset[3]], gpui_px(0.0));
      style.length(style.at.size[0], gpui_px(size[0]));
      style.length(style.at.size[1], gpui_px(size[1]));
      style.lengths(&style.at.border.corners, gpui_px(round));
      style.solid_background(color);
   });
   crate::modal::block_mouse(&mut shield);
   div_any(shield)
}

fn shape(div: &mut RawDiv, part: ScreenPart) {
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
      style_div(div, |style| {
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
      push_any(div, &mut picture);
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

fn place_part(div: &mut RawDiv, id: &[u8], solved: &Solved) {
   match id {
      b"title-bar" => {
         let rect = solved.rect(ScreenPart::TitleBar).unwrap_or(Rect {
            top: OUTSIDE,
            wide: layout::window_size()[0],
            ..Rect::default()
         });
         style_div(div, |style| {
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
            style_div(div, |style| {
               style.lengths(
                  &[style.at.size[0], style.at.min_size[0], style.at.max_size[0]],
                  wide,
               );
            });
         }
      },
      b"window-controls" => {
         let title = solved.rect(ScreenPart::TitleBar);
         let right = layout::window_size()[0];
         style_div(div, |style| {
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
            style_div(div, |style| {
               style.length(style.at.max_size[1], gpui_px(bar.tall));
               style.set(style.at.overflow.x, OVERFLOW_HIDDEN);
               style.set(style.at.overflow.y, OVERFLOW_HIDDEN);
            });
         }
      },
      b"composer-area" => place_message(div, solved),
      b"member-list-aside" => {
         if let Some(rect) = layout::rect_of(ScreenPart::Members) {
            let round = layout::piece(ScreenPart::Members).and_then(|piece| piece.round);
            style_div(div, |style| {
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
            style_div(div, |style| {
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

fn place_message(div: &mut RawDiv, solved: &Solved) {
   if layout::is_hidden(ScreenPart::MessageBox) {
      style_div(div, |style| put(style, None, [0.0; 2]));
      return;
   }
   let (Some(rect), Some(pane)) = (
      solved.rect(ScreenPart::MessageBox),
      layout::measured(ScreenPart::Chat),
   ) else {
      return;
   };
   let flows = close(rect.bottom(), pane.bottom()) && !layout::is_free(ScreenPart::MessageBox);
   style_div(div, |style| {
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
         bar.length(bar.at.size[0], crate::gpui::W_FULL);
         bar.length(bar.at.size[1], gpui_px(bar_px()));
         bar.float(bar.at.flex.shrink, 0.0);
      }
      if let Some(&column) = unsafe { children(root, found) }.last() {
         unsafe {
            styled(column, found, |style| {
               style.length(style.at.size[1], crate::gpui::W_FULL);
               style.length(style.at.size[0], crate::gpui::W_FULL);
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
   let rail = RAIL.get().map_or(0.0, |rail| unsafe { rail() });
   for child in unsafe { children(body, found) } {
      let _ = unsafe {
         styled(child, found, |style| {
            place_panel(style, servers, channels, rail)
         })
      };
   }
}

fn place_panel(style: &Style, servers: bool, channels: bool, rail: f32) {
   if style.read(style.at.position) != ABSOLUTE {
      return;
   }
   let [_, right, bottom, left] = style.at.inset;
   if PANEL_ON_TOP.load(Ordering::Acquire) {
      style.length(bottom, style.read_length(right));
      style.length(
         style.at.size[1],
         gpui_px(HEADER_HEIGHT + panel_height() + 2.0 * PANEL_MARGIN),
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
   let usual = unsafe { RAIL.get()?() };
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
