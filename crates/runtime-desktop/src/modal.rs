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
mod parts;
mod press;
mod redraw;
mod spec;
mod stage;
mod tree;
mod typed_values;
mod typing;
mod window;
mod windows;
mod work;

use phoenix_hook::image::Image;

#[cfg(all(windows, x86_desktop))]
pub use self::press::push_growing;
#[cfg(windows)] pub use self::redraw::hook_redraw;
use self::windows::{
   WINDOWS,
   Windows,
};
pub use self::{
   choice::*,
   escape::{
      hook_dismiss,
      register_escape,
   },
   fields::{
      FieldOnPage,
      field_to_search,
      has_fields,
   },
   form::{
      FieldForSetting,
      ask_for_text,
      ask_where_from,
      open_setting_editor,
   },
   overlay::{
      frames,
      hooked,
      rendered,
      saw_window,
      settings_drawn_after,
   },
   press::{
      BUBBLING,
      CAPTURING,
      append_listener,
      block_mouse,
      eat_presses,
      hovered,
      interactivity,
      is_left,
      on_mouse_press,
      stop_propagation,
   },
   redraw::{
      force_redraw,
      redraw_overlays,
      request_animation_frame,
   },
   spec::{
      DialogButton,
      DialogSection,
      ModalRow,
      PageDialogSpec,
      WhenPressed,
   },
   stage::{
      open_page,
      open_page_instead_of,
      swap_page,
      take_page_down,
   },
   typed_values::{
      clear_page_field,
      fill_fields_again,
      prepare_page,
      recycle_page,
      recycle_replaced,
   },
   windows::{
      BOX_NAME_CALL,
      sideways,
   },
};
#[cfg(any(x86_desktop, target_os = "macos"))]
pub use self::{
   form::enter_sends,
   stage::is_visible as is_open,
};
#[cfg(x86_desktop)]
pub use self::{
   press::{
      MouseButton,
      mouse_button,
   },
   windows::{
      can_set_box_name,
      set_box_name,
   },
};
use crate::{
   gpui,
   located::{
      self,
      LazyMap,
   },
};

fn find_mouse_block(image: &Image<'static>, ix: &LazyMap<'_>, room: usize) {
   match located::MOUSE_BLOCKING.get(ix) {
      Ok(field) => press::found_blocking(field, room),
      Err(err) => {
         log::warn!("desktop modal: {err}, dialogs let hover, scroll and release through");
      },
   }
   match located::HITBOX_BEHAVIOR.get(ix) {
      Ok(found) => crate::picker::install(image, found.insert_hitbox),
      Err(err) => log::info!("desktop picker: {err}"),
   }
}

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
   let Some(kit) = gpui::toolkit().filter(|kit| kit.holds_elements()) else {
      return log::warn!("windows: GPUI's builders are missing, no dialogs");
   };
   fields::find(ix);
   let found = match located::MODAL.get(ix) {
      Ok(found) => found,
      Err(err) => {
         #[cfg(arm64_desktop)]
         press::find_mouse_alone(ix);
         return log::warn!("windows: {err}, no dialogs in Discord's look");
      },
   };
   press::found_mouse(found.dismiss);
   find_mouse_block(image, ix, kit.layout.div.interactivity.bytes);
   let windows = match Windows::new(found) {
      Ok(windows) => WINDOWS.get_or_init(|| windows),
      Err(err) => return log::warn!("windows: {err}, no dialogs in Discord's look"),
   };
   if overlay::install(image, ix, windows.found()) {
      windows::find_scale(ix);
      crate::notices::enable(redraw::find_next_frame(ix));
   }
}
