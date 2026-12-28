mod access;
pub mod blur;
mod emoji_check;
mod entry;
pub mod menu;
mod patch;
pub mod rail_pill;
pub mod spotify;
pub mod staff;
mod table;

#[cfg(desktop_locators)] pub mod autocomplete;
#[cfg(desktop_locators)] pub mod blob_mask;
#[cfg(desktop_locators)] pub mod body_layout;
#[cfg(desktop_locators)] pub mod build_expiry;
#[cfg(desktop_locators)] pub mod call_idle;
#[cfg(desktop_locators)] pub mod calls;
#[cfg(desktop_locators)] pub mod camera;
#[cfg(desktop_locators)] pub mod channel;
#[cfg(desktop_locators)] pub mod channel_line;
#[cfg(desktop_locators)] pub mod chat;
#[cfg(desktop_locators)] pub mod clickable;
#[cfg(desktop_locators)] pub mod clipboard;
#[cfg(desktop_locators)] pub mod commands;
#[cfg(desktop_locators)] pub mod composer;
#[cfg(desktop_locators)] pub mod counts;
#[cfg(desktop_locators)] pub mod debug_layout;
#[cfg(desktop_locators)] pub mod dismiss_stack;
#[cfg(desktop_locators)] pub mod dm_list;
#[cfg(desktop_locators)] pub mod emoji_menu;
#[cfg(desktop_locators)] pub mod favorite_media;
#[cfg(desktop_locators)] pub mod fields;
#[cfg(desktop_locators)] pub mod folder_icon;
#[cfg(desktop_locators)] pub mod folder_menu;
#[cfg(desktop_locators)] pub mod forward;
#[cfg(desktop_locators)] mod frame;
#[cfg(desktop_locators)] pub mod frames;
#[cfg(desktop_locators)] pub mod front_account;
#[cfg(desktop_locators)] pub mod gateway;
#[cfg(desktop_locators)] pub mod gif_menu;
#[cfg(desktop_locators)] pub mod gif_picker;
#[cfg(desktop_locators)] pub mod go_live;
#[cfg(desktop_locators)] pub mod gpui;
#[cfg(desktop_locators)] pub mod gpui_layout;
#[cfg(desktop_locators)] pub mod header;
#[cfg(desktop_locators)] pub mod hosted;
#[cfg(desktop_locators)] pub mod hover_delete;
#[cfg(desktop_locators)] pub mod http;
#[cfg(desktop_locators)] pub mod image;
#[cfg(desktop_locators)] pub mod installed_build;
#[cfg(desktop_locators)] mod linux;
#[cfg(desktop_locators)] pub mod macos;
#[cfg(desktop_locators)] pub mod mana_theme;
#[cfg(desktop_locators)] pub mod media_viewer;
#[cfg(desktop_locators)] pub mod mention_color;
#[cfg(desktop_locators)] pub mod message;
#[cfg(desktop_locators)] pub mod message_fade;
#[cfg(desktop_locators)] mod metallib;
#[cfg(desktop_locators)] pub mod modal;
#[cfg(desktop_locators)] pub mod own_buttons;
#[cfg(desktop_locators)] pub mod own_drawing;
#[cfg(desktop_locators)] pub mod parts;
#[cfg(desktop_locators)] pub mod pending;
#[cfg(desktop_locators)] pub mod post_bar;
#[cfg(desktop_locators)] pub mod profile_card;
#[cfg(desktop_locators)] pub mod profile_roles;
#[cfg(desktop_locators)] pub mod rail;
#[cfg(desktop_locators)] pub mod rail_entries;
#[cfg(desktop_locators)] pub mod rail_folders;
#[cfg(desktop_locators)] pub mod reaction_pill;
#[cfg(desktop_locators)] pub mod reactions;
#[cfg(desktop_locators)] pub mod ready;
#[cfg(desktop_locators)] pub mod resend;
#[cfg(desktop_locators)] mod restart;
#[cfg(desktop_locators)] pub mod role_menu;
#[cfg(desktop_locators)] pub mod rows;
#[cfg(desktop_locators)] pub mod scale_fade;
#[cfg(desktop_locators)] pub mod scroll;
#[cfg(desktop_locators)] pub mod select;
#[cfg(desktop_locators)] pub mod selectable;
#[cfg(desktop_locators)] pub mod serde_layout;
#[cfg(desktop_locators)] pub mod server_tooltip;
#[cfg(desktop_locators)] pub mod settings;
#[cfg(desktop_locators)] pub mod side_panel;
#[cfg(desktop_locators)] pub mod sounds;
#[cfg(desktop_locators)] mod spirv;
#[cfg(desktop_locators)] pub mod sticker;
#[cfg(desktop_locators)] pub mod stream;
#[cfg(desktop_locators)] pub mod stream_codec;
#[cfg(desktop_locators)] pub mod stream_menu;
#[cfg(desktop_locators)] pub mod stream_picture;
#[cfg(desktop_locators)] pub mod svg;
#[cfg(desktop_locators)] mod terms;
#[cfg(desktop_locators)] pub mod text_end;
#[cfg(desktop_locators)] pub mod titlebar;
#[cfg(desktop_locators)] pub mod tokio;
#[cfg(desktop_locators)] pub mod user_link;
#[cfg(desktop_locators)] pub mod user_panel;
#[cfg(desktop_locators)] pub mod video;
#[cfg(desktop_locators)] pub mod views;
#[cfg(desktop_locators)] pub mod voice_join;
#[cfg(desktop_locators)] pub mod voice_name;
#[cfg(desktop_locators)] pub mod voice_request;
#[cfg(desktop_locators)] pub mod voice_slot;
#[cfg(desktop_locators)] pub mod voice_volume;
#[cfg(desktop_locators)] pub mod wheel;

pub use self::{
   access::*,
   emoji_check::*,
   entry::*,
   patch::*,
   table::*,
};
#[cfg(desktop_locators)]
pub use self::{
   frame::*,
   linux::*,
   restart::*,
};
use crate::{
   Found,
   index::{
      Func,
      Index,
   },
};

pub fn resolve_font<'ix>(ix: &'ix Index<'ix>) -> Found<Func<'ix>> {
   let users = ix.literal(b"failed to resolve font");
   users.callers().one("resolve_font")
}

pub fn media_fetch<'ix>(ix: &'ix Index<'ix>) -> Found<Func<'ix>> {
   const FETCH: &str = "libdiscord_media::fetch";
   ix.tracing(FETCH).one(FETCH)
}

#[cfg(desktop_locators)]
pub(crate) fn hosted_type(ix: &Index<'_>, path: &str) -> Vec<usize> {
   let names = ["mana_html", "leyline"].map(|krate| format!("{krate}::hosted::{path}"));
   names
      .iter()
      .flat_map(|name| ix.text(name.as_bytes()))
      .collect()
}
