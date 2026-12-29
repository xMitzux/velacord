use std::{
   cell::Cell,
   ffi::c_void,
   slice,
   sync::{
      Mutex,
      OnceLock,
      PoisonError,
   },
};

use phoenix_hook::image::Image;
use phoenix_sigs::locate::{
   CodePatch,
   apply_patches,
   channel::{
      ChannelColumn,
      ResizeGate,
   },
};

use crate::{
   accessories::invalidate_discord_windows,
   detour::{
      Original,
      function_at,
   },
   located::{
      CHANNEL_SIDEBAR,
      LazyMap,
   },
   switches::{
      Flag,
      Number,
      Users,
   },
};

type WidthFn = unsafe extern "C" fn(*const c_void, *const c_void) -> f32;
type LayOutFn = unsafe extern "C" fn(*const c_void, *const c_void, *const c_void);
type ServersFn = unsafe extern "C" fn() -> f32;
type CoveredFn = unsafe extern "C" fn(*const c_void, *const c_void) -> bool;

const WHAT: &str = "channel sidebar";
const LINE: f32 = 1.0;
const AS_IS: f32 = 1.0;

static WIDTH: Original<WidthFn> = Original::new();
static COLUMN: Original<WidthFn> = Original::new();
static LAY_OUT: Original<LayOutFn> = Original::new();
static COVERED: Original<CoveredFn> = Original::new();
static SERVERS: OnceLock<ServersFn> = OnceLock::new();
static READY: Flag = Flag::off();

static FOLDERS: Users = Users::none();
static FOLDED: Flag = Flag::off();
static STRETCH: Number = Number::new(AS_IS);
static FIXED: Number = Number::new(0.0);
static LAST: Number = Number::new(0.0);
static HANDLE: OnceLock<CodePatch> = OnceLock::new();
static HANDLE_GONE: Mutex<bool> = Mutex::new(false);

thread_local! {
   static MEASURING: Cell<bool> = const { Cell::new(false) };
}

fn measuring<T>(measure: impl FnOnce() -> T) -> T {
   let before = MEASURING.replace(true);
   let measured = measure();
   MEASURING.set(before);
   measured
}

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
   match CHANNEL_SIDEBAR.get(ix) {
      Ok(found) => {
         SERVERS.get_or_init(|| function_at(found.rail));
         READY.turn(unsafe { hook(image, &found) });
      },
      Err(err) => log::warn!("{WHAT}: {err}, it stays"),
   }
}

unsafe fn hook(image: &Image<'static>, found: &ChannelColumn) -> bool {
   let at_site = |site: usize| unsafe {
      crate::detour::hook_call::<WidthFn>(
         image,
         site,
         column_at_its_call as *const () as usize,
         WHAT,
      )
      .is_some()
   };
   let handle = || {
      match found.gate {
         ResizeGate::Field(place) => {
            HANDLE.get_or_init(|| place);
            true
         },
         ResizeGate::Call { covered: at, site } => unsafe {
            if cfg!(arm64_desktop) {
               COVERED.at_entry(image, at, covered, WHAT)
            } else {
               COVERED.at_call(image, site, covered, WHAT)
            }
         },
      }
   };
   let hooked = unsafe {
      let column = COLUMN.at_entry(image, found.column, column, WHAT) || at_site(found.column_at);
      WIDTH.at_entry(image, found.width, width, WHAT)
         && column
         && LAY_OUT.at_entry(image, found.publish, lay_out, WHAT)
         && found.workspace_site.is_none_or(at_site)
         && handle()
   };
   if hooked {
      log::info!(
         "{WHAT}: hooked, width @ {:#x}, column @ {:#x}",
         found.width,
         found.column
      );
   }
   hooked
}

pub fn ready() -> bool {
   READY.is_on()
}

pub fn collapse(on: bool) -> bool {
   if !ready() {
      return false;
   }
   let mut changed = false;
   if on {
      FOLDERS.join(|| {
         changed = FOLDED.turn(true);
         true
      });
   } else {
      FOLDERS.leave(|| changed = FOLDED.turn(false));
   }
   follow_handle();
   if changed {
      invalidate_discord_windows();
   }
   true
}

pub fn collapsed() -> bool {
   FOLDED.is_on()
}

pub fn last_width() -> f32 {
   LAST.get()
}

pub fn stretch(factor: f32) {
   let factor = if factor.is_finite() {
      factor.clamp(0.5, 2.0)
   } else {
      AS_IS
   };
   if STRETCH.set(factor) {
      follow_handle();
      invalidate_discord_windows();
   }
}

pub fn force(width: Option<f32>) {
   FIXED.set(width.unwrap_or_default());
   if follow_handle() {
      invalidate_discord_windows();
   }
}

fn fixed() -> Option<f32> {
   Some(FIXED.get()).filter(|width| *width > 0.0)
}

fn stretched(own: f32, servers: f32, factor: f32) -> f32 {
   if (factor - AS_IS).abs() > 0.001 {
      (own - servers).mul_add(factor, servers).round()
   } else {
      own
   }
}

fn handle_is_useless() -> bool {
   collapsed() || fixed().is_some() || (STRETCH.get() - AS_IS).abs() > 0.001
}

fn follow_handle() -> bool {
   let (Some(place), Some(state)) = (HANDLE.get(), phoenix_runtime::state()) else {
      return false;
   };
   let wanted = handle_is_useless();
   let mut gone = HANDLE_GONE.lock().unwrap_or_else(PoisonError::into_inner);
   if *gone == wanted {
      return false;
   }
   match unsafe { apply_patches(&state.image, slice::from_ref(place), wanted) } {
      Ok(()) => {
         *gone = wanted;
         true
      },
      Err(err) => {
         log::error!("{WHAT}: handle flag: {err}");
         false
      },
   }
}

fn servers() -> Option<f32> {
   SERVERS.get().map(|servers| unsafe { servers() })
}

unsafe extern "C" fn width(root: *const c_void, cx: *const c_void) -> f32 {
   if collapsed()
      && MEASURING.get()
      && let Some(servers) = servers()
   {
      return servers + LINE;
   }
   let own = WIDTH.function();
   let own = unsafe { own(root, cx) };
   let full = stretched(own, servers().unwrap_or_default(), STRETCH.get());
   LAST.set(full);
   fixed().unwrap_or(full)
}

unsafe extern "C" fn column(root: *const c_void, cx: *const c_void) -> f32 {
   let column = COLUMN.function();
   measuring(|| unsafe { column(root, cx) })
}

unsafe extern "C" fn column_at_its_call(root: *const c_void, cx: *const c_void) -> f32 {
   measuring(|| unsafe { width(root, cx) })
}

unsafe extern "C" fn lay_out(root: *const c_void, target: *const c_void, cx: *const c_void) {
   let lay_out = LAY_OUT.function();
   measuring(|| unsafe { lay_out(root, target, cx) });
}

unsafe extern "C" fn covered(root: *const c_void, extra: *const c_void) -> bool {
   handle_is_useless() || {
      let covered = COVERED.function();
      unsafe { covered(root, extra) }
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn only_the_channels_stretch_not_the_servers() {
      assert!((stretched(312.0, 72.0, 1.5) - 432.0).abs() < f32::EPSILON);
      assert!((stretched(312.5, 72.0, 1.0) - 312.5).abs() < f32::EPSILON);
   }

   #[test]
   fn measuring_ends_where_it_began() {
      assert!(!MEASURING.get());
      measuring(|| {
         measuring(|| assert!(MEASURING.get()));
         assert!(MEASURING.get());
      });
      assert!(!MEASURING.get());
   }
}
