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

pub mod account_in_front;
pub mod autocomplete;
pub mod blob_mask;
pub mod body_layout;
pub mod build_age;
pub mod call_idle;
pub mod calls;
pub mod camera;
pub mod channel;
pub mod channel_line;
pub mod chat;
pub mod clickable;
pub mod clipboard;
pub mod commands;
pub mod composer;
pub mod counts;
pub mod debug_shape;
pub mod dismiss_stack;
pub mod dm_list;
pub mod emoji_menu;
pub mod fade_times;
pub mod favorite_media;
pub mod fields;
pub mod folder_icon;
pub mod folder_menu;
pub mod forward;
mod frame;
pub mod gateway;
pub mod gif_menu;
pub mod gif_picker;
pub mod go_live;
pub mod gpui;
pub mod gpui_layout;
pub mod header;
pub mod hosted;
pub mod hover_delete;
pub mod http;
pub mod image;
pub mod installed_build;
pub mod join_calls;
mod linux;
pub mod macos;
pub mod mana_theme;
pub mod media_viewer;
pub mod mention_color;
pub mod message;
mod metallib;
pub mod modal;
pub mod own_buttons;
pub mod own_drawing;
pub mod parts;
pub mod pending;
pub mod picker_frame;
pub mod post_bar;
pub mod profile_card;
pub mod rail;
pub mod rail_entries;
pub mod rail_folders;
pub mod reaction_pill;
pub mod reactions;
pub mod ready;
pub mod resend;
mod restart;
pub mod role_menu;
pub mod roles_in_profile;
pub mod rows;
pub mod scale_fade;
pub mod scroll;
pub mod select;
pub mod selectable;
pub mod serde_shape;
pub mod server_tooltip;
pub mod settings;
pub mod side_panel;
pub mod sounds;
mod spirv;
pub mod sticker;
pub mod stream;
pub mod stream_codec;
pub mod stream_menu;
pub mod stream_picture;
pub mod svg;
mod terms;
pub mod text_end;
pub mod titlebar;
pub mod tokio;
pub mod views;
pub mod wheel;

pub mod name_in_voice;
pub mod voice_request;
pub mod voice_slot;
pub mod voice_volume;

pub mod link_to_person;
pub mod user_panel;

pub mod video;

pub use self::{
   access::*,
   emoji_check::*,
   entry::*,
   frame::*,
   linux::*,
   patch::*,
   restart::*,
   table::*,
};
use crate::{
   Found,
   index::{
      CodeMap,
      Func,
   },
};

pub fn find_font<'ix>(ix: &'ix CodeMap<'ix>) -> Found<Func<'ix>> {
   let users = ix.literal(b"failed to resolve font");
   users.callers().one("resolve_font")
}

pub fn fetch_of_media<'ix>(ix: &'ix CodeMap<'ix>) -> Found<Func<'ix>> {
   const FETCH: &str = "libdiscord_media::fetch";
   ix.tracing(FETCH).one(FETCH)
}

pub(crate) fn type_of_control(ix: &CodeMap<'_>, path: &str) -> Vec<usize> {
   let names = ["mana_html", "leyline"].map(|krate| format!("{krate}::hosted::{path}"));
   names
      .iter()
      .flat_map(|name| ix.text(name.as_bytes()))
      .collect()
}
