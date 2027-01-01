#![cfg(any(windows, target_os = "macos", target_os = "linux"))]

#[cfg(x86_desktop)] mod above;
mod accessories;
mod account_in_front;
mod answers;
mod arrange;
mod audio;
mod badges;
#[cfg(x86_desktop)] pub mod blur;
mod border_scroll;
mod brand;
mod build_guard;
mod builtins;
mod cache;
mod call_bar;
#[cfg(windows)] mod call_check;
mod call_idle;
mod camera;
#[cfg(windows)]
#[path = "../../inject/src/channel.rs"]
mod channel;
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
mod design_file;
mod desk;
mod desktop;
mod detour;
mod discord;
mod discord_version;
#[cfg(x86_desktop)] mod dm_list;
mod double_click;
mod emoji;
mod emoji_menu;
mod emoji_style;
#[cfg(any(x86_desktop, target_os = "macos"))]
mod enter_to_send;
#[cfg(x86_desktop)] mod fade_times;
#[cfg(x86_desktop)] mod favorite_media;
mod fetch;
mod folder_icons;
#[cfg(all(windows, x86_desktop))] mod folders;
#[cfg(windows)] mod frame_limit;
mod gate;
mod gateway_send;
mod gif_menu;
#[cfg(any(x86_desktop, arm64_desktop))] mod gif_paste;
mod gif_picker;
#[cfg(windows)] mod go_live;
mod glass;
mod gpui;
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
#[cfg(any(x86_desktop, arm64_desktop))] mod join_calls;
mod known_message;
#[cfg(target_os = "macos")] mod krisp;
mod layout;
mod layout_edit;
#[cfg(unix)] mod library;
mod located;
mod lock;
mod looks;
pub mod mana_theme;
mod managed;
mod markup;
mod members;
#[cfg(windows)] mod memory;
#[cfg(x86_desktop)] mod mention_colors;
mod message;
mod modal;
#[cfg(all(windows, x86_desktop))] mod native_div;
mod notices;
mod observers;
mod onboarding;
mod os;
#[cfg(all(windows, x86_desktop))] mod own_buttons;
#[cfg(any(windows, target_os = "linux"))] mod own_discord;
mod pending_delete;
mod picker;
mod picture;
#[cfg(x86_desktop)] mod picture_cache;
mod picture_viewer;
mod place;
#[cfg(x86_desktop)] mod post_bar;
mod presses;
mod profile_card;
#[cfg(x86_desktop)] mod reaction_faces;
mod reactions;
mod ready;
mod recovery;
#[cfg(any(x86_desktop, target_os = "macos"))] mod redraw;
#[cfg(not(any(x86_desktop, target_os = "macos")))]
#[path = "redraw/plain.rs"]
mod redraw;
mod removal;
#[cfg(x86_desktop)] mod reply_mention;
#[cfg(any(windows, target_os = "linux"))] mod resend;
mod restart;
#[cfg(any(windows, target_os = "linux"))]
mod restart_question;
mod rich_presence;
mod rows;
mod safe_mode;
mod same_text;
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
mod sound_level;
mod staff;
mod sticker;
mod sticker_icons;
mod stream;
mod stream_codec;
mod super_reactions;
mod switches;
mod system;
mod tested_builds;
mod text_end;
mod threads;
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
#[cfg(all(windows, x86_desktop))] mod voice_request;
#[cfg(windows)] mod voice_unblock;
#[cfg(x86_desktop)] mod volume_boost;
mod web_font;
mod whats_new;
#[cfg(all(target_os = "linux", x86_desktop))] mod wheel;
mod window_font;
#[cfg(any(x86_desktop, target_os = "macos"))]
mod window_keys;
mod window_theme;

use desktop::{
   Desktop,
   updates::{
      has_newest_loader,
      plugin_count,
      restart_for_update,
      waits_for_restart,
   },
};
use detour::{
   X86_STUB,
   with_result_place,
};
pub use install::{
   only_lift_gate,
   prepare,
   start,
};
