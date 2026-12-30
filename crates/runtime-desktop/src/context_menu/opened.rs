use phoenix_hook::image::Image;
use phoenix_runtime::WhereInMenu;

use super::{
   entries::{
      Target,
      is_used,
   },
   message::remember,
   native::{
      self,
      append_rows,
   },
};
use crate::{
   detour::{
      Original,
      guarded,
   },
   double_click,
   host::{
      Parts,
      nth_word,
   },
   located::{
      LazyMap,
      MESSAGE_CONTEXT_MENU,
   },
};

static BUILD: Original<BuildMenuCall> = Original::new();
static PLACES: std::sync::OnceLock<Places> = std::sync::OnceLock::new();

struct Places {
   id:      usize,
   message: usize,
   channel: usize,
}

pub(super) fn is_hooked() -> bool {
   BUILD.is_hooked()
}

pub(super) fn install(image: &Image<'static>, ix: &LazyMap<'_>) -> bool {
   let menu = match MESSAGE_CONTEXT_MENU.get(ix) {
      Ok(menu) => menu,
      Err(err) => {
         log::warn!("menus: {err}, nothing is added");
         return false;
      },
   };
   if let Err(err) = native::found(ix, &menu) {
      log::warn!("menus: {err}, nothing is added");
      return false;
   }
   PLACES.get_or_init(|| {
      Places {
         id:      menu.about.id,
         message: menu.about.message,
         channel: if crate::X86_STUB {
            menu.about.home
         } else {
            menu.about.channel
         },
      }
   });
   let what = "menus: can't follow the one on messages";
   let is_hooked = unsafe { BUILD.at_entry(image, menu.build, built, what) };
   if is_hooked {
      log::info!("menus: following the one on messages, {menu:x?}");
   }
   is_hooked
}

fn is_wanted() -> bool {
   #[cfg(all(windows, x86_desktop))]
   let hovers = crate::hover_delete::watching();
   #[cfg(not(all(windows, x86_desktop)))]
   let hovers = false;
   is_used(WhereInMenu::Message) || double_click::pending() || hovers
}

unsafe fn finish(list: *mut Parts, target: Target) {
   if list.is_null() {
      return;
   }
   let message = target.id;
   if let Some(press) = double_click::claim_press(message) {
      let pressed = guarded(|| {
         native::menu()
            .is_some_and(|menu| unsafe { menu.press(list, &press.item, press.window, press.app) })
      });
      if pressed == Some(true) {
         double_click::pressed(message);
         return;
      }
   }
   if double_click::hidden(message) {
      unsafe { (*list).len = 0 };
   } else if message != 0 && is_used(WhereInMenu::Message) {
      unsafe { append_rows(list, target) };
   }
}

#[cfg(not(arm64_desktop))]
type BuildMenuCall =
   unsafe extern "C" fn(*mut Parts, *const u8, usize, usize, u64, u64, u64, u64) -> *mut Parts;

#[cfg(not(arm64_desktop))]
unsafe fn target_of(input: *const u8) -> Option<Target> {
   let places = PLACES.get().filter(|_| !input.is_null() && is_wanted())?;
   unsafe {
      let id = nth_word(input, places.id) as u64;
      let message = std::ptr::with_exposed_provenance::<u8>(nth_word(input, places.message));
      if message.is_null() {
         return Some(Target::message(id, 0));
      }
      remember(message, id);
      let channel = nth_word(message, places.channel) as u64;
      Some(Target::message(id, channel))
   }
}

#[cfg(not(arm64_desktop))]
unsafe extern "C" fn built(
   out: *mut Parts,
   input: *const u8,
   a2: usize,
   a3: usize,
   s0: u64,
   s1: u64,
   s2: u64,
   s3: u64,
) -> *mut Parts {
   let target = unsafe { target_of(input) }.unwrap_or(Target::message(0, 0));
   #[cfg(all(windows, x86_desktop))]
   crate::hover_delete::menu_opened(target.id);
   let made = unsafe { BUILD.function()(out, input, a2, a3, s0, s1, s2, s3) };
   unsafe { finish(out, target) };
   made
}

#[cfg(arm64_desktop)]
type BuildMenuCall = unsafe extern "C" fn(
   *const u8,
   usize,
   usize,
   usize,
   usize,
   usize,
   usize,
   usize,
   f64,
   f64,
   f64,
   f64,
) -> Parts;

#[cfg(arm64_desktop)]
unsafe fn target_of(input: *const u8) -> Option<Target> {
   let is_id = |id: &u64| (1 << 32..1 << 63).contains(id);
   let places = PLACES.get().filter(|_| !input.is_null() && is_wanted())?;
   unsafe {
      let id = Some(nth_word(input, places.id) as u64).filter(is_id)?;
      let message = std::ptr::with_exposed_provenance::<u8>(nth_word(input, places.message));
      if is_used(WhereInMenu::Message) && !message.is_null() {
         remember(message, id);
      }
      let channel = Some(nth_word(input, places.channel) as u64).filter(is_id)?;
      Some(Target::message(id, channel))
   }
}

#[cfg(arm64_desktop)]
unsafe extern "C" fn built(
   input: *const u8,
   a1: usize,
   a2: usize,
   a3: usize,
   a4: usize,
   a5: usize,
   a6: usize,
   a7: usize,
   f0: f64,
   f1: f64,
   f2: f64,
   f3: f64,
) -> Parts {
   let target = unsafe { target_of(input) };
   let build = BUILD.function();
   let mut made = unsafe { build(input, a1, a2, a3, a4, a5, a6, a7, f0, f1, f2, f3) };
   if let Some(target) = target {
      unsafe { finish(&raw mut made, target) };
   }
   made
}
