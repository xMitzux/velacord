mod actions;
mod body;
mod choice;
mod code;
mod escape;
mod fields;
mod form;
mod images;
mod list;
mod motion;
mod overlay;
mod page_fields;
mod parts;
mod press;
mod redraw;
mod spec;
mod stage;
mod tree;
mod window;
mod windows;
mod work;

use phoenix_hook::image::Image;

#[cfg(windows)] pub use self::redraw::install_redraw;
use self::windows::{
   WINDOWS,
   Windows,
};
pub use self::{
   choice::*,
   escape::{
      install_dismiss,
      register_escape,
   },
   fields::{
      PageField,
      has_entities,
      search_field,
   },
   form::{
      Prompt,
      SettingField,
      open_install_url,
      open_prompt,
      open_setting_editor,
   },
   overlay::{
      frames,
      hooked,
      rendered,
      settings_drawn_after,
      window_seen,
   },
   page_fields::{
      clear_page_field,
      prime_page,
      recycle_page,
      recycle_replaced,
      refill_page_fields,
   },
   press::{
      PHASE_BUBBLE,
      PHASE_CAPTURE,
      block_mouse,
      hovered,
      interactivity,
      listen_mouse_down,
      push_listener,
      stop_propagation,
      swallow_presses,
   },
   redraw::{
      force_redraw,
      refresh_overlays,
      request_animation_frame,
   },
   spec::{
      ModalButton,
      ModalRow,
      ModalSection,
      OnPress,
      PageModalSpec,
   },
   stage::{
      close_page,
      open_page,
      open_page_closing,
      replace_page,
   },
   windows::{
      DIV_ID,
      sideways,
   },
};
#[cfg(any(x86_desktop, target_os = "macos"))]
pub use self::{
   form::submit_on_enter,
   stage::is_visible as is_open,
};
#[cfg(x86_desktop)]
pub use self::{
   press::{
      MouseButton,
      mouse_button,
   },
   windows::{
      set_div_id,
      supports_div_id,
   },
};
use crate::{
   gpui,
   located::{
      self,
      LazyIndex,
   },
};

fn find_mouse_block(image: &Image<'static>, ix: &LazyIndex<'_>, room: usize) {
   match located::HITBOX_BEHAVIOR.get(ix) {
      Ok(found) => {
         press::found_blocking(&found, room);
         crate::picker::install(image, found.insert_hitbox);
      },
      Err(err) => {
         log::warn!("desktop modal: {err}, dialogs let hover, scroll and release through");
      },
   }
}

pub fn install(image: &Image<'static>, ix: &LazyIndex<'_>) {
   let Some(kit) = gpui::toolkit().filter(|kit| kit.holds_elements()) else {
      return log::warn!("desktop modal: GPUI builders unavailable, skipping");
   };
   let found = match located::MODAL.get(ix) {
      Ok(found) => found,
      Err(err) => {
         #[cfg(arm64_desktop)]
         press::find_mouse_alone(ix);
         return log::warn!("desktop modal: {err}, native modals disabled");
      },
   };
   press::found_mouse(found.dismiss);
   find_mouse_block(image, ix, kit.layout.div.interactivity.bytes);
   let windows = match Windows::new(found) {
      Ok(windows) => WINDOWS.get_or_init(|| windows),
      Err(err) => return log::warn!("desktop modal: {err}, native modals disabled"),
   };
   fields::find(ix);
   if overlay::install(image, ix, windows.found()) {
      windows::find_scale(ix);
      crate::notices::enable(redraw::find_next_frame(ix));
   }
}
