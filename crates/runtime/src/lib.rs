mod about;
pub mod account;
pub mod arguments;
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
pub mod own_voice;
mod parallel;
pub mod permissions;
mod platform;
mod proto;
pub mod remote;
pub mod repos;
mod restarts;
mod running;
pub mod seal;
pub mod shared;
#[path = "../../inject/src/signing.rs"] mod signing;
pub mod store;
mod systems_of_plugin;
pub mod theme_in_use;
pub mod traffic;
pub mod update;
pub mod wasm;
pub mod whole_file;

pub use crate::{
   about::{
      Choice,
      Chosen,
      Control,
      Header,
      IdKind,
      PluginFacts,
      PluginStatus,
      Setting,
      join_ids,
      split_ids,
      valid_id,
   },
   error::{
      Error,
      Refusal,
   },
   installs::{
      Uninstalled,
      add_from_file,
      install,
      store_code,
      uninstall,
   },
   manage::{
      SwitchTrouble,
      bundled,
      crc_of_code,
      installed_crc,
      is_installed,
      is_outdated,
      load_all_again,
      memory_peak,
      outdated,
      plugin,
      plugins,
      press,
      reach,
      reach_of_component,
      reload,
      set_enabled,
      set_setting,
      sha256_of_code,
      ships,
   },
   platform::*,
   restarts::{
      ask_for_restart,
      awaiting_restart,
      drop_restart,
      propose_waiting_restart,
   },
   running::{
      Plugin,
      Started,
      State,
      WASM_START,
      allow_shell,
      allow_staff,
      hook,
      hook_found,
      is_shell_allowed,
      is_staff_allowed,
      is_wasm,
      mark_shell,
      never_ran,
      only_once,
      platform,
      redraw_settings,
      safe_mode,
      set_files_dir,
      set_platform,
      start_with_hooks,
      state,
      target,
      toast,
      turn_safe_mode,
   },
   shared::hex,
   systems_of_plugin::PluginSystems,
   wasm::{
      composer::{
         before_sending as wasm_on_send,
         emoji as wasm_emoji_pick,
         looks_into_sends as wasm_intercepts_sends,
         sticker as wasm_sticker_pick,
      },
      lock_screen::{
         before_plugins as lock_before_plugins,
         entered as lock_entered,
      },
      marks::{
         active as wasm_decorates,
         draw_single as wasm_decorate_with,
         render as wasm_decorate,
         render_tried as wasm_decorate_tried,
      },
      moves::moved as wasm_place_moved,
      tabs::opened as wasm_tab_opened,
      ui::{
         asked as wasm_action_asked,
         emoji_press as wasm_emoji_press,
         entries_below as wasm_menu_children,
         gesture_of_two_taps as wasm_double_tap,
         join_calls as wasm_voice_join,
         page_event as wasm_page_event,
         press as wasm_action_press,
         press_on_gif as wasm_gif_press,
         press_place as wasm_slot_press,
         pressed as wasm_button_pressed,
         pressed_in_menu as wasm_menu_press,
         single_tapped as wasm_single_tap,
         single_taps as wasm_single_taps,
         slots as wasm_slots,
         sticker_press as wasm_sticker_press,
         submitted as wasm_submitted,
         was_menu_wanted as wasm_menu_asked,
      },
   },
};
pub(crate) use crate::{
   error::io_error,
   installs::{
      add,
      add_verified,
   },
   manage::try_to_switch,
   restarts::needs_restart,
};

pub fn wasm_dm_event(event: lists::DmEvent) {
   if let Some(host) = wasm::host() {
      host.dm_event(event);
   }
}
