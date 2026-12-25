use std::{
   cell::Cell,
   ffi::c_void,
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
};

use phoenix_hook::image::Image;
use phoenix_sigs::locate::{
   CodePatch,
   apply_all,
   channel::HandleGate,
};

type WidthFn = unsafe extern "C" fn(*const c_void, *const c_void) -> f32;
type PublishFn = unsafe extern "C" fn(*const c_void, *const c_void, *const c_void);
type RailFn = unsafe extern "C" fn() -> f32;
type CoveredFn = unsafe extern "C" fn(*const c_void, *const c_void) -> bool;

const RAIL_BORDER: f32 = 1.0;
const OWN_WIDTH: f32 = 1.0;
const NARROWEST: f32 = 0.5;
const WIDEST: f32 = 2.0;

static COLLAPSED: AtomicBool = AtomicBool::new(false);
static WIDTH: OnceLock<WidthFn> = OnceLock::new();
static COLUMN: OnceLock<WidthFn> = OnceLock::new();
static PUBLISH: OnceLock<PublishFn> = OnceLock::new();
static RAIL: OnceLock<RailFn> = OnceLock::new();
static COVERED: OnceLock<CoveredFn> = OnceLock::new();
static FLAG: OnceLock<CodePatch> = OnceLock::new();
static LAST_WIDTH: AtomicU32 = AtomicU32::new(0);
static STRETCH: AtomicU32 = AtomicU32::new(OWN_WIDTH.to_bits());
static FORCED: AtomicU32 = AtomicU32::new(0);
static READY: AtomicBool = AtomicBool::new(false);
static HOLDERS: Mutex<usize> = Mutex::new(0);
static HANDLE_GONE: Mutex<bool> = Mutex::new(false);

thread_local! {
   static LAYOUT: Cell<bool> = const { Cell::new(false) };
}

pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   let found = match crate::located::CHANNEL_SIDEBAR.get(ix) {
      Ok(found) => found,
      Err(err) => {
         log::warn!("channel sidebar: {err}, it stays");
         return;
      },
   };
   let _ = RAIL.set(unsafe { std::mem::transmute::<usize, RailFn>(found.rail) });
   let column = hook(
      image,
      &COLUMN,
      found.column,
      column_detour as *const () as usize,
   ) || hook_width_call(image, found.column_site);
   let hooked = hook(
      image,
      &WIDTH,
      found.width,
      width_detour as *const () as usize,
   ) && column
      && hook(
         image,
         &PUBLISH,
         found.publish,
         publish_detour as *const () as usize,
      )
      && found
         .workspace_site
         .is_none_or(|site| hook_width_call(image, site))
      && match found.gate {
         HandleGate::Call { covered, site } => hook_covered(image, covered, site),
         HandleGate::Field(patch) => FLAG.set(patch).is_ok(),
      };
   READY.store(hooked, Ordering::Release);
}

#[cfg(arm64_desktop)]
fn hook_covered(image: &Image<'static>, covered: usize, _site: usize) -> bool {
   hook(
      image,
      &COVERED,
      covered,
      covered_detour as *const () as usize,
   )
}

#[cfg(not(arm64_desktop))]
fn hook_covered(image: &Image<'static>, _covered: usize, site: usize) -> bool {
   match unsafe { image.hook_call(site, &[], covered_detour as *const () as usize) } {
      Ok(original) => {
         let _ = COVERED.set(unsafe { std::mem::transmute::<usize, CoveredFn>(original) });
         log::info!("channel sidebar: hooked the handle's gate call @ {site:#x}");
         true
      },
      Err(err) => {
         log::warn!("channel sidebar: handle gate call @ {site:#x}: {err}");
         false
      },
   }
}

fn hook_width_call(image: &Image<'static>, site: usize) -> bool {
   match unsafe { image.hook_call(site, &[], column_width_detour as *const () as usize) } {
      Ok(_) => {
         log::info!("channel sidebar: hooked the width call @ {site:#x}");
         true
      },
      Err(err) => {
         log::warn!("channel sidebar: width call @ {site:#x}: {err}");
         false
      },
   }
}

fn hook<F: Copy>(image: &Image<'static>, slot: &OnceLock<F>, target: usize, detour: usize) -> bool {
   let Some(original) = (unsafe { crate::hook::<F>(image, target, detour, "channel sidebar") })
   else {
      return false;
   };
   let _ = slot.set(original);
   log::info!("channel sidebar: hooked @ {target:#x}");
   true
}

pub fn collapse(hold: bool) -> bool {
   if !ready() {
      return false;
   }
   let mut holders = HOLDERS.lock().unwrap_or_else(PoisonError::into_inner);
   *holders = if hold {
      *holders + 1
   } else {
      holders.saturating_sub(1)
   };
   let collapsed = *holders > 0;
   let changed = COLLAPSED.swap(collapsed, Ordering::AcqRel) != collapsed;
   drop(holders);
   follow_handle();
   if changed {
      crate::accessories::invalidate_discord_windows();
   }
   true
}

pub fn collapsed() -> bool {
   COLLAPSED.load(Ordering::Acquire)
}

pub fn last_width() -> f32 {
   f32::from_bits(LAST_WIDTH.load(Ordering::Acquire))
}

pub fn stretch(factor: f32) {
   let factor = if factor.is_finite() {
      factor.clamp(NARROWEST, WIDEST)
   } else {
      OWN_WIDTH
   };
   if STRETCH.swap(factor.to_bits(), Ordering::AcqRel) != factor.to_bits() {
      follow_handle();
      crate::accessories::invalidate_discord_windows();
   }
}

pub fn force(width: Option<f32>) {
   FORCED.store(width.unwrap_or(0.0).to_bits(), Ordering::Release);
   if follow_handle() {
      crate::accessories::invalidate_discord_windows();
   }
}

fn hides_handle() -> bool {
   collapsed() || stretched() || forced().is_some()
}

fn follow_handle() -> bool {
   let (Some(patch), Some(state)) = (FLAG.get(), phoenix_runtime::state()) else {
      return false;
   };
   let mut gone = HANDLE_GONE.lock().unwrap_or_else(PoisonError::into_inner);
   let hides = hides_handle();
   if *gone == hides {
      return false;
   }
   if let Err(err) = unsafe { apply_all(&state.image, std::slice::from_ref(patch), hides) } {
      log::error!("channel sidebar: handle flag: {err}");
      return false;
   }
   *gone = hides;
   true
}

fn forced() -> Option<f32> {
   Some(f32::from_bits(FORCED.load(Ordering::Acquire))).filter(|width| *width > 0.0)
}

fn stretch_factor() -> f32 {
   f32::from_bits(STRETCH.load(Ordering::Acquire))
}

fn stretched() -> bool {
   (stretch_factor() - OWN_WIDTH).abs() > 0.001
}

pub fn ready() -> bool {
   READY.load(Ordering::Acquire)
}

unsafe extern "C" fn width_detour(root: *const c_void, cx: *const c_void) -> f32 {
   if COLLAPSED.load(Ordering::Acquire)
      && LAYOUT.get()
      && let Some(rail) = RAIL.get()
   {
      return unsafe { rail() } + RAIL_BORDER;
   }
   let width = *WIDTH.wait();
   let own = unsafe { width(root, cx) };
   let rail = RAIL.get().map_or(0.0, |rail| unsafe { rail() });
   let full = if stretched() { (rail + (own - rail) * stretch_factor()).round() } else { own };
   LAST_WIDTH.store(full.to_bits(), Ordering::Release);
   forced().unwrap_or(full)
}

unsafe extern "C" fn column_detour(root: *const c_void, cx: *const c_void) -> f32 {
   let column = *COLUMN.wait();
   let outer = LAYOUT.replace(true);
   let width = unsafe { column(root, cx) };
   LAYOUT.set(outer);
   width
}

unsafe extern "C" fn column_width_detour(root: *const c_void, cx: *const c_void) -> f32 {
   let outer = LAYOUT.replace(true);
   let width = unsafe { width_detour(root, cx) };
   LAYOUT.set(outer);
   width
}

unsafe extern "C" fn publish_detour(root: *const c_void, target: *const c_void, cx: *const c_void) {
   let publish = *PUBLISH.wait();
   let outer = LAYOUT.replace(true);
   unsafe { publish(root, target, cx) };
   LAYOUT.set(outer);
}

unsafe extern "C" fn covered_detour(root: *const c_void, extra: *const c_void) -> bool {
   if hides_handle() {
      return true;
   }
   let covered = *COVERED.wait();
   unsafe { covered(root, extra) }
}
