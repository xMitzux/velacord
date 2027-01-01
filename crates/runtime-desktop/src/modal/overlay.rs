use std::{
   ffi::c_void,
   ptr,
   slice,
   sync::{
      OnceLock,
      atomic::{
         AtomicU64,
         Ordering,
      },
   },
   thread,
   time::Duration,
};

use phoenix_hook::image::Image;
use phoenix_sigs::{
   Found,
   locate::{
      modal::{
         Deferred,
         Modal,
         Scope,
      },
      scroll::PushToVec,
      settings,
   },
};

use super::{
   escape::register_escape,
   parts::covering,
   press::push_growing,
   redraw::redraw_overlays,
   stage,
   typing,
   window,
   windows::WINDOWS,
};
use crate::{
   detour::{
      Original,
      X86_STUB,
      function_at,
      guarded,
      with_result_place,
   },
   gpui::{
      self,
      BareBox,
      Make2,
      RawElement,
      Scratch,
   },
   host::Parts,
   located::{
      self,
      LazyMap,
   },
   notices,
   picker,
   switches::Flag,
};

type DrawOverlays = unsafe extern "C" fn(
   *mut Parts,
   usize,
   usize,
   usize,
   usize,
   usize,
   usize,
   usize,
   usize,
   usize,
   usize,
   usize,
) -> *mut Parts;
type DrawSettings =
   unsafe extern "C" fn(*mut RawElement, *mut c_void, *mut c_void, *mut c_void) -> *mut RawElement;
type AddLayer = unsafe extern "C" fn(*mut Parts, *mut RawElement);
type Layer = fn(*mut c_void, *mut c_void) -> Option<BareBox>;

const ARGUMENT_LIMIT: usize = 12;

struct Args {
   count: usize,
   scope: Option<Scope>,
}

static ARGS: OnceLock<Args> = OnceLock::new();
static OVERLAYS: Original<DrawOverlays> = Original::new();
static SETTINGS: Original<DrawSettings> = Original::new();
static DEFERRED: OnceLock<Deferred> = OnceLock::new();
static SAW_WINDOW: Flag = Flag::off();
static WAS_DRAWN: Flag = Flag::off();
static OVER_SETTINGS: Flag = Flag::off();
static FRAMES: AtomicU64 = AtomicU64::new(0);
static SETTINGS_SPOT: AtomicU64 = AtomicU64::new(0);

pub fn hooked() -> bool {
   OVERLAYS.is_hooked()
}

pub fn saw_window() -> bool {
   SAW_WINDOW.is_on()
}

pub fn rendered() -> bool {
   WAS_DRAWN.is_on()
}

pub fn frames() -> u64 {
   FRAMES.load(Ordering::Acquire)
}

impl Args {
   fn new(count: usize, scope: Option<Scope>) -> Result<Self, String> {
      let most = if X86_STUB { ARGUMENT_LIMIT } else { 8 };
      if (2..=most).contains(&count) {
         Ok(Self { count, scope })
      } else {
         Err(format!("{count} arguments for Workspace::render_overlays"))
      }
   }

   fn is_ours(&self, args: &[usize; ARGUMENT_LIMIT]) -> bool {
      self.scope.is_none_or(|Scope { arg, value }| {
         args
            .get(arg)
            .is_none_or(|arg| arg.to_le_bytes()[0] == value)
      })
   }

   fn window_and_context(&self, args: &[usize; ARGUMENT_LIMIT]) -> [*mut c_void; 2] {
      [2, 1].map(|back| ptr::with_exposed_provenance_mut(args[self.count - back]))
   }
}

const unsafe fn app_of(context: *mut c_void) -> *mut c_void {
   if context.is_null() {
      return ptr::null_mut();
   }
   unsafe { context.cast::<*mut c_void>().read() }
}

#[cfg(any(x86_desktop, target_os = "macos"))]
fn seen(window: *mut c_void, app: *mut c_void) {
   use crate::redraw::{
      Target,
      capture,
      watch_app,
   };
   unsafe {
      watch_app(app);
      capture(Target::Overlays, window);
   }
}

#[cfg(not(any(x86_desktop, target_os = "macos")))]
const fn seen(_window: *mut c_void, _app: *mut c_void) {}

unsafe extern "C" fn draw_overlays(
   out: *mut Parts,
   a1: usize,
   a2: usize,
   a3: usize,
   a4: usize,
   a5: usize,
   a6: usize,
   a7: usize,
   a8: usize,
   a9: usize,
   a10: usize,
   a11: usize,
) -> *mut Parts {
   static IS_STRANGE: Flag = Flag::off();
   let theirs = OVERLAYS.function();
   let theirs = || unsafe { theirs(out, a1, a2, a3, a4, a5, a6, a7, a8, a9, a10, a11) };
   let all = [
      out.expose_provenance(),
      a1,
      a2,
      a3,
      a4,
      a5,
      a6,
      a7,
      a8,
      a9,
      a10,
      a11,
   ];
   let Some(args) = ARGS.get().filter(|args| args.is_ours(&all)) else {
      return theirs();
   };
   let [window, context] = args.window_and_context(&all);
   let app = unsafe { app_of(context) };
   if !context.is_null() {
      unsafe {
         crate::mana_theme::flush_pending(app);
         crate::stream::renew(app);
         crate::profile_card::remember(context);
      }
   }
   seen(window, app);
   let drawn = theirs();
   SAW_WINDOW.turn(true);
   FRAMES.fetch_add(1, Ordering::AcqRel);
   if unsafe { holds_list(out) } {
      gpui::inside_app(app, || draw_ours(out, window, app));
   } else if IS_STRANGE.turn(true) {
      log::warn!(
         "windows: no Vec<AnyElement> came from render_overlays, so this frame has no dialogs or \
          banners"
      );
   }
   drawn
}

const unsafe fn holds_list(place: *const Parts) -> bool {
   const LONGEST: usize = 1 << 16;
   if place.is_null() {
      return false;
   }
   let Parts { cap, ptr, len } = unsafe { place.read() };
   len <= cap && cap <= LONGEST && (cap == 0 || ptr != 0)
}

fn draw_ours(list: *mut Parts, window: *mut c_void, app: *mut c_void) {
   guarded(|| {
      if let Some(frost) = crate::glass::frost().and_then(BareBox::into_element) {
         unsafe { put_first(list, frost) };
      }
   });
   guarded(|| draw_window(list, window, app));
   guarded(picker::begin_frame);
   let layers: &[Layer] = &[
      picker::overlay,
      #[cfg(x86_desktop)]
      crate::image_zoom::overlay,
      |window, app| unsafe { notices::build(window, app) },
      crate::layout_edit::overlay,
      |_, _| curtain(),
   ];
   for layer in layers {
      guarded(|| {
         if let Some(layer) = layer(window, app) {
            unsafe { add(list, layer) };
         }
      });
   }
}

#[cfg(windows)]
fn curtain() -> Option<BareBox> {
   const NIGHT: u32 = 0xFF08_091C;
   let div = gpui::bare_box().filter(|_| crate::lock::is_on())?;
   Some(div.styled(|s| {
      covering(s);
      s.plain_ground(gpui::argb_as_hsla(NIGHT));
   }))
}

#[cfg(not(windows))]
const fn curtain() -> Option<BareBox> {
   None
}

fn draw_window(list: *mut Parts, window: *mut c_void, app: *mut c_void) {
   typing::goes_to(stage::open_number(), window);
   if !stage::is_visible() {
      OVER_SETTINGS.turn(false);
      return;
   }
   if OVER_SETTINGS.is_on() || app.is_null() || are_settings_open() {
      return;
   }
   if let Some(layer) = window::draw(window, app) {
      unsafe { add(list, layer) };
      register_escape("velacord-modal", window, app);
      WAS_DRAWN.turn(true);
   }
}

unsafe fn add(list: *mut Parts, layer: BareBox) {
   if let Some(layer) = layer.into_element() {
      unsafe { push(list, raised(layer)) };
   }
}

unsafe fn put_first(list: *mut Parts, layer: RawElement) {
   unsafe {
      let before = (*list).len;
      push(list, layer);
      let Parts { ptr, len, .. } = list.read();
      if len == before + 1 {
         let first = ptr::with_exposed_provenance_mut::<RawElement>(ptr);
         slice::from_raw_parts_mut(first, len).rotate_right(1);
      }
   }
}

unsafe fn push(list: *mut Parts, mut layer: RawElement) {
   let Some(windows) = WINDOWS.get() else {
      return;
   };
   match windows.found().push {
      PushToVec::Call(push) => unsafe { function_at::<AddLayer>(push)(list, &raw mut layer) },
      PushToVec::Grow(grow) => unsafe { push_growing(list.cast(), grow, layer) },
   }
}

fn raised(layer: RawElement) -> RawElement {
   const ABOVE_THE_PAGE: usize = 0x3FF;
   let Some((found, caller)) = DEFERRED.get().zip(gpui::caller_loc()) else {
      return layer;
   };
   let mut raw = Scratch::<0x40>::zeroed();
   raw.put(0, layer);
   raw.put(found.priority, ABOVE_THE_PAGE);
   let finish: Make2<RawElement, *mut Scratch<0x40>, *const c_void> = function_at(found.into_any);
   RawElement::built(|out| unsafe { finish(out, &raw mut raw, caller) })
}

pub fn settings_drawn_after(ms: u64) -> bool {
   SETTINGS_SPOT.load(Ordering::Acquire) > ms
}

fn are_settings_open() -> bool {
   const RECENT_MS: u64 = 500;
   const LATER: Duration = Duration::from_millis(RECENT_MS + 100);
   static LOOKS_AGAIN: Flag = Flag::off();
   let at = SETTINGS_SPOT.load(Ordering::Acquire);
   let is_recent = at > 0 && gpui::millis_now().saturating_sub(at) < RECENT_MS;
   if is_recent && LOOKS_AGAIN.turn(true) {
      thread::spawn(|| {
         thread::sleep(LATER);
         LOOKS_AGAIN.turn(false);
         redraw_overlays();
      });
   }
   is_recent
}

unsafe extern "C" fn draw_settings(
   out: *mut RawElement,
   layer: *mut c_void,
   window: *mut c_void,
   context: *mut c_void,
) -> *mut RawElement {
   let app = unsafe { app_of(context) };
   seen(window, app);
   let theirs = SETTINGS.function();
   let drawn = unsafe { theirs(out, layer, window, context) };
   SETTINGS_SPOT.store(gpui::millis_now().max(1), Ordering::Release);
   let is_open = stage::is_visible();
   let can_draw = !out.is_null() && !context.is_null();
   if can_draw || !is_open {
      OVER_SETTINGS.turn(is_open);
   }
   if can_draw {
      guarded(|| gpui::inside_app(app, || unsafe { draw_above(out, window, app, is_open) }));
   }
   drawn
}

unsafe fn draw_above(
   settings: *mut RawElement,
   window: *mut c_void,
   app: *mut c_void,
   is_open: bool,
) {
   typing::goes_to(stage::open_number(), window);
   let modal = is_open.then(|| window::draw(window, app)).flatten();
   if modal.is_some() {
      register_escape("velacord-modal-over-settings", window, app);
      WAS_DRAWN.turn(true);
   }
   let banners = unsafe { notices::build(window, app) };
   let curtain = curtain();
   if modal.is_none() && banners.is_none() && curtain.is_none() {
      return;
   }
   let whole = gpui::bare_box().map(|div| div.styled(covering));
   let whole = whole.and_then(|whole| whole.holding(unsafe { settings.read() }));
   if let Some(whole) = whole {
      let whole = whole.with_all(modal).with_all(banners);
      gpui::store_any(whole.with_all(curtain), settings);
   }
}

fn find_deferred(ix: &LazyMap<'_>) {
   let wrapped = |found: Deferred| -> Found<Deferred> {
      Ok(Deferred {
         into_any: with_result_place(found.into_any)?,
         ..found
      })
   };
   match located::DEFERRED.get(ix).and_then(wrapped) {
      Ok(found) => {
         DEFERRED.get_or_init(|| found);
      },
      Err(err) => log::warn!("desktop modal: {err}, raised parts of a page cover Velacord windows"),
   }
}

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>, found: &Modal) -> bool {
   find_deferred(ix);
   let args = match Args::new(found.overlay.args, found.overlay.scope) {
      Ok(args) => args,
      Err(err) => {
         log::warn!("desktop modal: {err}, skipping");
         return false;
      },
   };
   ARGS.get_or_init(|| args);
   let (target, what) = (
      found.overlay.draw,
      "windows: can't follow what is drawn on top",
   );
   if !unsafe { OVERLAYS.at_builder(image, target, draw_overlays, what) } {
      return false;
   }
   log::info!("windows: following Workspace::render_overlays at {target:#x}");
   install_settings(image, ix);
   true
}

fn install_settings(image: &Image<'static>, ix: &LazyMap<'_>) {
   match located::get("settings::layer_of_settings", || {
      settings::layer_of_settings(ix)
   }) {
      Ok(target) => {
         let what = "windows: can't follow the layer of Settings";
         if unsafe { SETTINGS.at_builder(image, target, draw_settings, what) } {
            log::info!("windows: following the layer of Settings at {target:#x}");
         }
      },
      Err(err) => log::warn!("windows: {err}, dialogs end up below Settings"),
   }
}

#[cfg(test)]
mod tests {
   use phoenix_sigs::layout::ELEMENT_SPACE;

   use super::*;

   #[test]
   fn a_window_stays_as_it_is_without_the_deferred_element() {
      let layer = RawElement([7; ELEMENT_SPACE]);
      assert_eq!(raised(layer).0, [7; ELEMENT_SPACE]);
   }

   #[test]
   fn the_window_and_its_context_come_last() {
      let all = std::array::from_fn(|at| at + 0x100);
      let args = Args::new(5, None).expect("five arguments");
      let last = args.window_and_context(&all).map(|place| place.addr());
      assert_eq!(last, [0x103, 0x104]);
      for count in [0, 1, ARGUMENT_LIMIT + 1] {
         assert!(Args::new(count, None).is_err(), "{count}");
      }
   }

   #[test]
   fn only_the_wanted_scope_is_ours() {
      let mut all = [0; ARGUMENT_LIMIT];
      all[3] = 0xAB02;
      let ours = |arg, value| {
         let args = Args::new(5, Some(Scope { arg, value }));
         args.expect("five arguments").is_ours(&all)
      };
      assert!(ours(3, 2) && !ours(3, 1) && ours(40, 1));
   }

   #[test]
   fn only_a_whole_list_is_written_to() {
      let holds = |cap, ptr, len| {
         let list = Parts { cap, ptr, len };
         unsafe { holds_list(&raw const list) }
      };
      assert!(holds(0, 8, 0) && holds(4, 0x1000, 4));
      assert!(!holds(4, 0x1000, 5));
      assert!(!holds(4, 0, 1));
      assert!(!holds((1 << 16) + 1, 0x1000, 1));
      assert!(!unsafe { holds_list(ptr::null()) });
   }
}
