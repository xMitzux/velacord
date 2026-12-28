#![cfg(any(windows, target_os = "macos", target_os = "linux"))]

#[cfg(x86_desktop)] mod above;
mod accessories;
mod answers;
mod arrange;
mod audio;
mod avatar_viewer;
mod backdrop;
mod badges;
#[cfg(x86_desktop)] pub mod blur;
mod brand;
mod builtins;
mod cache;
mod call_buttons;
#[cfg(windows)] mod call_check;
mod call_idle;
mod camera;
#[cfg(windows)]
#[path = "../../inject/src/channel.rs"]
mod channel;
mod channel_gate;
mod channel_line;
mod channels;
mod client_commands;
#[cfg(all(target_os = "linux", x86_desktop))] mod clipboard;
mod commands;
mod completions;
mod composer;
#[cfg(any(x86_desktop, target_os = "macos"))]
mod composer_keys;
mod config;
mod context_menu;
mod counts;
#[cfg(any(x86_desktop, target_os = "macos"))]
mod ctrl_enter;
mod design_file;
mod desk;
mod desktop;
mod detour;
mod discord;
mod discord_pins;
#[cfg(any(windows, target_os = "linux"))]
mod discord_prompt;
#[cfg(any(windows, target_os = "linux"))]
mod discord_update;
mod discord_version;
#[cfg(x86_desktop)] mod dm_list;
mod double_click;
mod edge_scroll;
mod emoji;
mod emoji_menu;
mod emoji_style;
#[cfg(x86_desktop)] mod favorite_media;
mod fetch;
mod folder_icons;
#[cfg(all(windows, x86_desktop))] mod folders;
#[cfg(windows)] mod frame_limit;
mod frames;
mod front_account;
mod gate;
mod gateway_send;
mod gif_menu;
#[cfg(any(x86_desktop, arm64_desktop))] mod gif_paste;
mod gif_picker;
#[cfg(windows)] mod go_live;
mod gpui;
mod gpui_font;
#[cfg(any(x86_desktop, target_os = "macos"))]
mod gpui_shortcuts;
mod gpui_theme;
mod headers;
mod health;
mod held_send;
mod holds;
mod host;
#[cfg(all(windows, x86_desktop))] mod hover_delete;
mod icons;
mod image_metadata;
mod image_server;
#[cfg(x86_desktop)] mod image_zoom;
mod install;
mod known_message;
#[cfg(target_os = "macos")] mod krisp;
mod layout;
mod layout_edit;
mod located;
mod looks;
pub mod mana_theme;
mod managed;
mod markup;
mod members;
#[cfg(windows)] mod memory;
#[cfg(x86_desktop)] mod mention_colors;
mod message;
#[cfg(x86_desktop)] mod message_fade;
mod modal;
#[cfg(all(windows, x86_desktop))] mod native_div;
mod notices;
mod observers;
mod onboarding;
mod os;
#[cfg(all(windows, x86_desktop))] mod own_buttons;
mod pending_delete;
mod picker;
mod picture;
#[cfg(x86_desktop)] mod picture_cache;
mod place;
#[cfg(x86_desktop)] mod post_bar;
mod presses;
mod profile_card;
#[cfg(x86_desktop)] mod reaction_faces;
mod reactions;
mod ready;
mod recovery;
#[cfg(any(x86_desktop, target_os = "macos"))] mod redraw;
mod removal;
#[cfg(x86_desktop)] mod reply_ping;
#[cfg(any(windows, target_os = "linux"))] mod resend;
mod restart;
mod rich_presence;
mod rows;
mod safe_mode;
mod selectable;
mod sends;
mod server_list;
mod server_tooltip;
mod settings;
mod shape;
#[cfg(all(windows, x86_desktop))] mod share;
mod shortcuts;
mod sidebar;
mod soon;
mod sound_volume;
mod staff;
mod sticker;
mod sticker_icons;
mod stream;
mod stream_codec;
mod super_reactions;
mod switches;
mod system;
mod text_end;
#[cfg(target_os = "linux")] mod titlebar;
mod toolbar;
mod upscale;
mod user_panel;
#[cfg(windows)]
#[path = "../../inject/src/version_info.rs"]
mod version_info;
mod views;
#[cfg(windows)] mod voice_buffer;
#[cfg(x86_desktop)] mod voice_colors;
#[cfg(any(x86_desktop, arm64_desktop))] mod voice_join;
#[cfg(all(windows, x86_desktop))] mod voice_request;
#[cfg(windows)] mod voice_unblock;
#[cfg(x86_desktop)] mod volume_boost;
mod web_font;
#[cfg(all(target_os = "linux", x86_desktop))] mod wheel;

use desktop::{
   Desktop,
   updates::{
      loader_is_installed,
      plugin_count,
      restart_after_update,
      update_is_staged,
   },
};
use detour::{
   X86_CODE,
   hook,
   hook_sret,
   sret_wrap,
};
pub use install::{
   open_gate_only,
   prepare,
   start,
};
