mod about;
pub mod account;
pub mod arguments;
pub mod atomic_file;
pub mod badge_exit;
pub mod calendar;
mod choices;
pub mod console;
pub mod debug;
pub mod delays;
pub mod discord;
pub mod display;
mod error;
pub mod favorites;
pub mod fetch;
pub mod gateway;
pub mod hidden_channels;
pub mod highlight;
pub mod installer;
mod installs;
pub mod lists;
pub mod local;
pub mod located;
mod manage;
pub mod markup;
pub mod missing;
pub mod native;
pub mod own_voice;
mod parallel;
pub mod permissions;
mod platform;
mod plugin_platform;
pub mod remote;
pub mod repos;
mod restarts;
mod running;
pub mod seal;
pub mod shared;
#[path = "../../inject/src/signing.rs"] mod signing;
pub mod store;
pub mod traffic;
pub mod update;
pub mod wasm;

pub use crate::{
   about::{
      Choice,
      Chosen,
      Control,
      Header,
      IdKind,
      PluginInfo,
      PluginState,
      Setting,
      join_ids,
      split_ids,
      valid_id,
   },
   error::{
      BadLink,
      Error,
      NotAPlugin,
   },
   installs::{
      Uninstalled,
      install,
      install_file,
      save_wasm,
      uninstall,
   },
   manage::{
      ToggleError,
      bundled,
      code_crc,
      code_sha256,
      component_reach,
      installed_crc,
      is_installed,
      memory_peak,
      plugin,
      plugins,
      press,
      reach,
      reload,
      reload_all,
      set_enabled,
      set_setting,
      ships,
   },
   platform::*,
   plugin_platform::PluginPlatform,
   restarts::{
      cancel_restart,
      offer_pending_restart,
      request_restart,
      restart_pending,
   },
   running::{
      Plugin,
      Started,
      State,
      WASM_MAGIC,
      first_time,
      hook,
      hook_walked,
      is_wasm,
      platform,
      refresh_settings,
      remote_shell_enabled,
      safe_mode,
      set_files_dir,
      set_platform,
      set_remote_shell_enabled,
      set_remote_shell_flag,
      set_safe_mode,
      set_staff_enabled,
      staff_enabled,
      start,
      start_hooked,
      state,
      target,
      toast,
   },
   shared::hex,
   wasm::{
      decorations::{
         active as wasm_decorates,
         render as wasm_decorate,
         render_one as wasm_decorate_with,
         render_tried as wasm_decorate_tried,
      },
      moves::moved as wasm_place_moved,
      picks::{
         emoji as wasm_emoji_pick,
         sticker as wasm_sticker_pick,
      },
      sends::{
         intercepts_sends as wasm_intercepts_sends,
         on_send as wasm_on_send,
      },
      tabs::opened as wasm_tab_opened,
      ui::{
         asked as wasm_action_asked,
         double_tapped as wasm_double_tap,
         emoji_press as wasm_emoji_press,
         gif_press as wasm_gif_press,
         menu_asked as wasm_menu_asked,
         menu_children as wasm_menu_children,
         menu_press as wasm_menu_press,
         page_event as wasm_page_event,
         press as wasm_action_press,
         press_slot as wasm_slot_press,
         pressed as wasm_button_pressed,
         single_tapped as wasm_single_tap,
         single_taps as wasm_single_taps,
         slots as wasm_slots,
         sticker_press as wasm_sticker_press,
         submitted as wasm_submitted,
         voice_join as wasm_voice_join,
      },
   },
};
pub(crate) use crate::{
   error::io_error,
   installs::{
      add,
      add_verified,
   },
   manage::try_set_enabled,
   restarts::needs_restart,
};

pub fn wasm_dm_event(event: lists::DmEvent) {
   if let Some(host) = wasm::host() {
      host.dm_event(event);
   }
}
