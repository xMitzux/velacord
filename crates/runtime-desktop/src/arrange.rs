use std::{
   ffi::c_void,
   panic::{
      self,
      AssertUnwindSafe,
   },
   sync::{
      Mutex,
      OnceLock,
      PoisonError,
      atomic::{
         AtomicBool,
         AtomicU32,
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
   Picture,
   Surfaces,
};
use phoenix_sigs::locate::{
   body_layout::BodyLayout,
   side_panel::SidePanel,
};

use crate::gpui::{
   RawDiv,
   Style,
   argb_to_hsla,
   color_behind,
   gpui_px,
   image_behind,
   push_any,
   style_div,
};

type RailFn = unsafe extern "C" fn() -> f32;
type DivNewFn = unsafe extern "C" fn(*mut RawDiv, *const c_void) -> *mut RawDiv;
type RowFn = unsafe extern "C" fn(*mut u8, *const c_void, *const c_void) -> *mut u8;

const ROW_REVERSE: u8 = 2;
const ABSOLUTE: u8 = 1;
const ELEMENT: u32 = 0;
const CHILD: usize = 0x20;
const MOST_CHILDREN: usize = 32;
const WORKSPACE: &[u8] = b"workspace";
const PANEL: &[u8] = b"user-panels-host";
const PANEL_MARGIN: f32 = 8.0;
const USUAL_PANEL_HEIGHT: f32 = 90.0;
const MOST_PANEL_HEIGHT: f32 = 700.0;
const HEADER_HEIGHT: f32 = 50.0;
const SAME_FRAME: Duration = Duration::from_micros(1500);
const SOLID: u32 = 0xFF00_0000;
const MEMBERS_WIDTH: f32 = 264.0;
const DIVIDER_WIDTH: f32 = 4.0;
const SMALLEST_WINDOW: f32 = 300.0;
const BLOCKS_MOUSE: u64 = 1;
const MOST_GAP: f32 = 24.0;
const MOST_ROUND: f32 = 40.0;

static ROW: OnceLock<RowFn> = OnceLock::new();
static PICTURE: Mutex<Option<Picture>> = Mutex::new(None);
static RAIL: OnceLock<RailFn> = OnceLock::new();
static FOUND: OnceLock<BodyLayout> = OnceLock::new();
static DIV_NEW: OnceLock<DivNewFn> = OnceLock::new();
static SIDE: OnceLock<SidePanel> = OnceLock::new();
static MEMBERS_LEFT: AtomicBool = AtomicBool::new(false);
static SERVERS_RIGHT: AtomicBool = AtomicBool::new(false);
static CHANNELS_RIGHT: AtomicBool = AtomicBool::new(false);
static PANEL_ON_TOP: AtomicBool = AtomicBool::new(false);
static PANEL_HEIGHT: AtomicU32 = AtomicU32::new(USUAL_PANEL_HEIGHT.to_bits());
static WINDOW_HEIGHT: AtomicU32 = AtomicU32::new(0);
static BODY_HEIGHT: AtomicU32 = AtomicU32::new(0);
static SURFACES: Mutex<Option<Surfaces>> = Mutex::new(None);

pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   install_bars(image, ix);
   install_members(image, ix);
}

fn install_members(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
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
   let Some(side) = SIDE.get() else {
      return built;
   };
   if built.is_null() || (place.addr() != side.row && place.addr() != side.panel) {
      return built;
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
         style.set(style.at.flex_direction, ROW_REVERSE);
      }
   });
   built
}

pub fn dress(div: &mut RawDiv, id: &[u8]) {
   if id == WORKSPACE {
      dress_window(div);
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
   let room = panel_width();
   if apart() && room > 0.0 {
      style_div(div, |style| style.length(style.at.max_size[0], gpui_px(room)));
   }
}

fn dress_window(div: &mut RawDiv) {
   let frame = SURFACES
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .map(|surfaces| surfaces.frame);
   let picture = crate::picture::shown().and_then(|(url, strength)| image_behind(&url, strength));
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
   crate::sidebar::last_width() - rail - 2.0 * PANEL_MARGIN
}

fn panel_height() -> f32 {
   f32::from_bits(PANEL_HEIGHT.load(Ordering::Acquire))
}

fn list_reserve() -> f32 {
   panel_height() - PANEL_MARGIN
}

fn half_gap() -> f32 {
   SURFACES
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .map_or(0.0, |surfaces| limited(surfaces.gap, MOST_GAP) / 2.0)
}

pub fn measure(bounds: [f32; 4], behavior: u64) {
   let [left, top, wide, tall] = bounds;
   if left == 0.0 && top == 0.0 && tall > SMALLEST_WINDOW {
      WINDOW_HEIGHT.store(tall.to_bits(), Ordering::Release);
   }
   if close(wide, DIVIDER_WIDTH)
      && top < HEADER_HEIGHT
      && close(top + tall, f32::from_bits(WINDOW_HEIGHT.load(Ordering::Acquire)))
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
   let before = f32::from_bits(held.swap(tall.to_bits(), Ordering::AcqRel));
   if !close(before, tall) {
      crate::accessories::invalidate_discord_windows();
   }
}

fn close(left: f32, right: f32) -> bool {
   (left - right).abs() <= 1.0
}

fn whole_panel([left, top, _, tall]: [f32; 4]) -> Option<f32> {
   static OUTER: Mutex<Option<([f32; 3], Instant)>> = Mutex::new(None);
   let mut outer = OUTER.lock().unwrap_or_else(PoisonError::into_inner);
   let around = outer.take().filter(|([outer_left, outer_top, outer_bottom], at)| {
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
}

fn lowered_by(rail: bool, gap: f32) -> f32 {
   let header = if rail { HEADER_HEIGHT } else { 0.0 };
   header + panel_height() + 1.5 * PANEL_MARGIN + gap
}

fn make_room(div: &mut RawDiv, id: &[u8]) {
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
      (gap, panel_height() + 0.75 * PANEL_MARGIN - list_reserve())
   };
   let surfaces = *SURFACES.lock().unwrap_or_else(PoisonError::into_inner);
   let tall = f32::from_bits(BODY_HEIGHT.load(Ordering::Acquire));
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
      && let Some(mut behind) = color_behind(argb_to_hsla(color), [gap; 4], limited(round, MOST_ROUND))
   {
      push_any(div, &mut behind);
   }
}

fn paint(div: &mut RawDiv, id: &[u8]) {
   let Some(surfaces) = *SURFACES.lock().unwrap_or_else(PoisonError::into_inner) else {
      return;
   };
   let gap = limited(surfaces.gap, MOST_GAP) / 2.0;
   let color = match id {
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
      b"profile-popout" => {
         style_div(div, |style| style.solid_background(argb_to_hsla(crate::gpui_theme::card_mark(surfaces.profile))));
         return;
      },
      _ => return,
   };
   let round = limited(surfaces.round, MOST_ROUND);
   let longer = id == b"channels" && gap > 0.0 && under_panel();
   if longer
      && color >> 24 > 0
      && let Some(mut behind) = color_behind(argb_to_hsla(color), [0.0, 0.0, list_reserve(), 0.0], round)
   {
      push_any(div, &mut behind);
   }
   style_div(div, |style| {
      if color >> 24 > 0 && !longer {
         style.solid_background(argb_to_hsla(color));
      }
      if round > 0.0 {
         style.lengths(&style.at.corner_radii, gpui_px(round));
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

fn install_bars(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   let found = match crate::located::BODY_LAYOUT.get(ix) {
      Ok(found) => found,
      Err(err) => {
         log::warn!("arrange: {err}, the bars stay where Discord puts them");
         return;
      },
   };
   let _ = FOUND.set(found);
   if let Some(original) = unsafe {
      crate::hook::<RowFn>(image, found.func, row_detour as *const () as usize, "arrange")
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
   let _ = RAIL.set(unsafe { std::mem::transmute::<usize, RailFn>(rail) });
}

pub fn apart() -> bool {
   SERVERS_RIGHT.load(Ordering::Acquire) != CHANNELS_RIGHT.load(Ordering::Acquire)
}

pub fn apply(arrangement: &Arrangement) {
   let mut picture = PICTURE.lock().unwrap_or_else(PoisonError::into_inner);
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
   *SURFACES.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn set_surfaces(surfaces: Option<Surfaces>) {
   let mut held = SURFACES.lock().unwrap_or_else(PoisonError::into_inner);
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
   let servers = SERVERS_RIGHT.swap(servers_right, Ordering::AcqRel) != servers_right;
   let channels = CHANNELS_RIGHT.swap(channels_right, Ordering::AcqRel) != channels_right;
   let members = MEMBERS_LEFT.swap(members_left, Ordering::AcqRel) != members_left;
   let panel = PANEL_ON_TOP.swap(panel_on_top, Ordering::AcqRel) != panel_on_top;
   if servers || channels || members || panel {
      crate::accessories::invalidate_discord_windows();
   }
}

unsafe extern "C" fn row_detour(
   root: *mut u8,
   slots: *const c_void,
   cx: *const c_void,
) -> *mut u8 {
   let row = *ROW.wait();
   let built = unsafe { row(root, slots, cx) };
   let servers = SERVERS_RIGHT.load(Ordering::Acquire);
   let channels = CHANNELS_RIGHT.load(Ordering::Acquire);
   let turned = servers || channels || PANEL_ON_TOP.load(Ordering::Acquire);
   if turned && !built.is_null() {
      let _ = panic::catch_unwind(AssertUnwindSafe(|| unsafe { turn(built, servers, channels) }));
   }
   built
}

unsafe fn turn(root: *mut u8, servers: bool, channels: bool) {
   let Some(found) = FOUND.get() else { return };
   let Some(body) = (unsafe { children(root, found) })
      .last()
      .and_then(|&column| unsafe { children(column, found) }.last().copied())
   else {
      return;
   };
   if servers {
      unsafe { styled(root, found, |style| style.set(style.at.flex_direction, ROW_REVERSE)) };
   }
   if channels {
      unsafe { styled(body, found, |style| style.set(style.at.flex_direction, ROW_REVERSE)) };
   }
   let rail = RAIL.get().map_or(0.0, |rail| unsafe { rail() });
   for child in unsafe { children(body, found) } {
      let _ = unsafe { styled(child, found, |style| place_panel(style, servers, channels, rail)) };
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
   let reach = gpui_px(if servers == channels { -rail } else { 0.0 });
   if channels {
      let unset = style.read_length(right);
      let full = crate::sidebar::last_width();
      let width = if servers { full } else { full - rail };
      style.length(left, unset);
      style.length(right, reach);
      style.length(style.at.size[0], gpui_px(width));
   } else {
      style.length(left, reach);
   }
}

unsafe fn styled<T>(node: *mut u8, found: &BodyLayout, change: impl FnOnce(&Style) -> T) -> Option<T> {
   let held = unsafe { node.add(found.shared + found.style).cast::<*mut u8>().read() };
   if held.is_null() {
      return None;
   }
   Some(change(&Style::over(unsafe { held.add(found.shared) })?))
}

unsafe fn children(node: *mut u8, found: &BodyLayout) -> Vec<*mut u8> {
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
   if start.is_null() || count > MOST_CHILDREN {
      return Vec::new();
   }
   (0..count)
      .filter_map(|at| {
         let child = unsafe { start.add(at * CHILD) };
         let kind = unsafe { child.cast::<u32>().read() };
         let node = unsafe { child.add(8).cast::<*mut u8>().read() };
         (kind == ELEMENT && !node.is_null()).then_some(node)
      })
      .collect()
}

