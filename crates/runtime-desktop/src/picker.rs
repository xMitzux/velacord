use std::{
   ffi::c_void,
   mem::MaybeUninit,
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
};

use phoenix_hook::image::Image;

use crate::{
   gpui::{
      self,
      RawAnyElement,
      RawDiv,
      RcFnVtbl,
      W_FULL,
      argb_to_hsla,
      gpui_px,
   },
   modal,
   os,
};

#[repr(C)]
#[derive(Clone, Copy)]
struct Hitbox {
   id:       u64,
   bounds:   [f32; 4],
   mask:     [f32; 4],
   behavior: u64,
}

type InsertFn = unsafe extern "C" fn(*mut Hitbox, *mut c_void, *const [f32; 4], u32) -> *mut Hitbox;

const BUTTON: usize = 0x10;
const LEFT: u8 = 2;
const MOST_HITBOXES: usize = 20_000;
#[cfg(x86_desktop)]
const BLUR_PX: f32 = 10.0;
const FRAME_PX: f32 = 2.0;
const FRAME_COLOR: u32 = 0xFF58_65F2;
const REMOVE_COLOR: u32 = 0xFFF2_3F43;
const POSITION_ABSOLUTE: u8 = 1;
const REGIONS_FILE: &str = "quick-blur-regions.txt";

static ORIG: OnceLock<InsertFn> = OnceLock::new();
static PICKING: AtomicBool = AtomicBool::new(false);
static SHOWN: AtomicBool = AtomicBool::new(false);
static FRAME: Mutex<Vec<Hitbox>> = Mutex::new(Vec::new());
static LAST: Mutex<Vec<Hitbox>> = Mutex::new(Vec::new());
const MOST_POOLED: usize = 6_000;
static REGIONS: Mutex<Option<Vec<[f32; 4]>>> = Mutex::new(None);

static SHIELD_VTBL: RcFnVtbl = RcFnVtbl {
   drop_in_place: noop_drop as *const c_void,
   size:          0,
   align:         1,
   call_once:     shield_press as *const c_void,
   call_mut:      shield_press as *const c_void,
   call:          shield_press as *const c_void,
   extra:         ptr::null(),
};

const unsafe extern "C" fn noop_drop(_data: *mut u8) {}

pub fn install(image: &Image<'static>, insert_hitbox: usize) {
   if ORIG.get().is_some() || insert_hitbox == 0 {
      return;
   }
   if let Some(orig) = unsafe {
      crate::hook_sret::<InsertFn>(
         image,
         insert_hitbox,
         insert_detour as *const () as usize,
         "picker: insert_hitbox hook failed",
      )
   } {
      let _ = ORIG.set(orig);
      log::info!("picker: hitboxes are tracked while picking");
   }
}

unsafe extern "C" fn insert_detour(
   out: *mut Hitbox,
   window: *mut c_void,
   bounds: *const [f32; 4],
   behavior: u32,
) -> *mut Hitbox {
   let orig = *ORIG.get().expect("the detour only runs once ORIG is set");
   let out = unsafe { orig(out, window, bounds, behavior) };
   if !bounds.is_null() {
      crate::arrange::measure(
         window.addr(),
         unsafe { bounds.read_unaligned() },
         u64::from(behavior),
      );
   }
   if PICKING.load(Ordering::Relaxed) && !out.is_null() {
      let hit = unsafe { out.read_unaligned() };
      let mut frame = FRAME.lock().unwrap_or_else(PoisonError::into_inner);
      if frame.len() < MOST_HITBOXES {
         frame.push(hit);
      }
   }
   out
}

pub fn ready() -> bool {
   ORIG.get().is_some()
}

pub fn set_picking(on: bool) {
   PICKING.store(on, Ordering::Release);
   if !on {
      FRAME.lock().unwrap_or_else(PoisonError::into_inner).clear();
      LAST.lock().unwrap_or_else(PoisonError::into_inner).clear();
   }
   modal::refresh_overlays();
}

pub fn set_shown(on: bool) {
   SHOWN.store(on, Ordering::Release);
   modal::refresh_overlays();
}

pub fn clear() {
   with_regions(Vec::clear);
   save();
   modal::refresh_overlays();
}

fn with_regions<T>(f: impl FnOnce(&mut Vec<[f32; 4]>) -> T) -> T {
   let mut guard = REGIONS.lock().unwrap_or_else(PoisonError::into_inner);
   let regions = guard.get_or_insert_with(load);
   f(regions)
}

fn file() -> Option<std::path::PathBuf> {
   phoenix_runtime::state().map(|state| state.home.join(REGIONS_FILE))
}

fn load() -> Vec<[f32; 4]> {
   let Some(text) = file().and_then(|file| std::fs::read_to_string(file).ok()) else {
      return Vec::new();
   };
   text
      .lines()
      .filter_map(|line| {
         let numbers = line
            .split_whitespace()
            .filter_map(|part| part.parse::<f32>().ok())
            .collect::<Vec<_>>();
         <[f32; 4]>::try_from(numbers).ok()
      })
      .collect()
}

fn save() {
   let Some(file) = file() else {
      return;
   };
   let text = with_regions(|regions| {
      regions
         .iter()
         .map(|[x, y, w, h]| format!("{x} {y} {w} {h}\n"))
         .collect::<String>()
   });
   if let Err(err) = std::fs::write(&file, text) {
      log::warn!("picker: picks not saved: {err}");
   }
}

fn visible(hit: &Hitbox) -> Option<[f32; 4]> {
   let [bx, by, bw, bh] = hit.bounds;
   let [mx, my, mw, mh] = hit.mask;
   let left = bx.max(mx);
   let top = by.max(my);
   let right = (bx + bw).min(mx + mw);
   let bottom = (by + bh).min(my + mh);
   let rect = [left, top, right - left, bottom - top];
   (rect.iter().all(|value| value.is_finite()) && rect[2] >= 2.0 && rect[3] >= 2.0).then_some(rect)
}

const fn area(rect: &[f32; 4]) -> f32 {
   rect[2] * rect[3]
}

fn contains(outer: &[f32; 4], inner: &[f32; 4]) -> bool {
   let center = [inner[0] + inner[2] / 2.0, inner[1] + inner[3] / 2.0];
   center[0] >= outer[0]
      && center[0] <= outer[0] + outer[2]
      && center[1] >= outer[1]
      && center[1] <= outer[1] + outer[3]
}

fn target(window: *const c_void, bigger: bool) -> Option<[f32; 4]> {
   let last = LAST.lock().unwrap_or_else(PoisonError::into_inner);
   let biggest = last
      .iter()
      .filter_map(visible)
      .map(|rect| area(&rect))
      .fold(0.0f32, f32::max);
   let mut under = last
      .iter()
      .filter(|hit| modal::hovered(ptr::from_ref(*hit).cast::<c_void>(), window))
      .filter_map(visible)
      .filter(|rect| area(rect) <= biggest / 2.0)
      .collect::<Vec<_>>();
   drop(last);
   under.sort_by(|left, right| area(left).total_cmp(&area(right)));
   under.dedup_by(|left, right| (area(left) - area(right)).abs() < 4.0);
   let first = *under.first()?;
   if !bigger {
      return Some(first);
   }
   under
      .iter()
      .find(|rect| rect[2] > first[2] + 4.0 || rect[3] > first[3] + 4.0)
      .copied()
      .or(Some(first))
}

unsafe fn shield_press(
   _data: *const u8,
   event: *mut u8,
   phase: u8,
   _hitbox: *const c_void,
   window: *const c_void,
   app: *mut u8,
) {
   let _ = std::panic::catch_unwind(|| {
      if phase != modal::PHASE_CAPTURE || !PICKING.load(Ordering::Acquire) {
         return;
      }
      if unsafe { event.add(BUTTON).read() } != LEFT {
         return;
      }
      unsafe { modal::stop_propagation(app) };
      let bigger = os::tap_modifiers().shift;
      let Some(rect) = target(window, bigger) else {
         return;
      };
      with_regions(|regions| {
         if let Some(at) = regions.iter().position(|region| contains(region, &rect)) {
            regions.remove(at);
         } else {
            regions.push(rect);
         }
      });
      save();
      modal::refresh_overlays();
   });
}

pub fn begin_frame() {
   if !PICKING.load(Ordering::Acquire) {
      return;
   }
   let frame = std::mem::take(&mut *FRAME.lock().unwrap_or_else(PoisonError::into_inner));
   if frame.is_empty() {
      return;
   }
   let mut pool = LAST.lock().unwrap_or_else(PoisonError::into_inner);
   if pool.len() + frame.len() > MOST_POOLED {
      let keep = MOST_POOLED.saturating_sub(frame.len());
      let cut = pool.len().saturating_sub(keep);
      pool.drain(..cut);
   }
   for hit in frame {
      if let Some(seen) = pool.iter_mut().find(|seen| {
         seen.bounds == hit.bounds && seen.mask == hit.mask && seen.behavior == hit.behavior
      }) {
         *seen = hit;
      } else {
         pool.push(hit);
      }
   }
}

fn placed(rect: [f32; 4]) -> Option<RawDiv> {
   let mut div = gpui::raw_div()?;
   gpui::style_div(&mut div, |s| {
      s.set(s.at.position, POSITION_ABSOLUTE);
      s.length(s.at.inset[0], gpui_px(rect[1]));
      s.length(s.at.inset[3], gpui_px(rect[0]));
      s.length(s.at.size[0], gpui_px(rect[2]));
      s.length(s.at.size[1], gpui_px(rect[3]));
   });
   Some(div)
}

#[cfg(x86_desktop)]
fn frosted(rect: [f32; 4]) -> Option<RawAnyElement> {
   let mut div = placed(rect)?;
   gpui::style_div(&mut div, |s| s.lengths(&s.at.border.corners, gpui_px(4.0)));
   let mut any = MaybeUninit::<RawAnyElement>::uninit();
   gpui::write_any(div, any.as_mut_ptr());
   crate::blur::backdrop_any(unsafe { any.assume_init() }, BLUR_PX).ok()
}

fn blurred(rect: [f32; 4]) -> Option<RawAnyElement> {
   #[cfg(x86_desktop)]
   if let Some(done) = frosted(rect) {
      return Some(done);
   }
   let mut cover = placed(rect)?;
   gpui::style_div(&mut cover, |s| {
      s.lengths(&s.at.border.corners, gpui_px(4.0));
      s.solid_background([0.0, 0.0, 0.1, 0.92]);
   });
   let mut any = MaybeUninit::<RawAnyElement>::uninit();
   gpui::write_any(cover, any.as_mut_ptr());
   Some(unsafe { any.assume_init() })
}

fn frame(rect: [f32; 4], remove: bool) -> Option<RawDiv> {
   let grown = [
      rect[0] - FRAME_PX,
      rect[1] - FRAME_PX,
      rect[2] + FRAME_PX * 2.0,
      rect[3] + FRAME_PX * 2.0,
   ];
   let mut div = placed(grown)?;
   let color = if remove { REMOVE_COLOR } else { FRAME_COLOR };
   gpui::style_div(&mut div, |s| {
      s.lengths(&s.at.border.widths, gpui_px(FRAME_PX));
      s.hsla(s.at.border.color, argb_to_hsla(color));
      s.lengths(&s.at.border.corners, gpui_px(4.0));
   });
   Some(div)
}

pub fn overlay(window: *mut c_void, app: *mut c_void) -> Option<RawDiv> {
   let picking = PICKING.load(Ordering::Acquire);
   let regions = if SHOWN.load(Ordering::Acquire) {
      with_regions(|regions| regions.clone())
   } else {
      Vec::new()
   };
   if !picking && regions.is_empty() {
      return None;
   }
   let mut root = gpui::raw_div()?;
   gpui::style_div(&mut root, |s| {
      s.set(s.at.position, POSITION_ABSOLUTE);
      s.lengths(&s.at.inset, gpui_px(0.0));
      s.lengths(&s.at.size, W_FULL);
   });
   for rect in &regions {
      if let Some(mut any) = blurred(*rect) {
         gpui::push_any(&mut root, &mut any);
      }
   }
   if picking {
      if let Some(rect) = target(window, os::tap_modifiers().shift) {
         let remove = regions.iter().any(|region| contains(region, &rect));
         if let Some(div) = frame(rect, remove) {
            root = gpui::push_div(root, div);
         }
      }
      modal::listen_mouse_down(&mut root, ptr::dangling_mut::<u8>(), &SHIELD_VTBL);
      unsafe { modal::request_animation_frame(window, app) };
   }
   Some(root)
}
