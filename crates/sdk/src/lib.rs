#[doc(hidden)] pub mod guest;
#[doc(hidden)] pub mod raw;

pub mod app;
pub mod build;
pub mod chat;
pub mod commands;
pub mod data;
pub mod desktop;
pub mod events;
pub mod json;
pub mod looks;
pub mod marks;
pub mod menus;
pub mod options;
mod plugin;
pub mod rest;
pub mod rights;
pub mod screen;
pub mod since;
pub mod status;
pub mod store;
pub mod tone;
mod trouble;
pub mod tweaks;
pub mod typing;
pub mod web;
pub mod wire;
pub mod wording;

pub use data::{
   Message,
   Tree,
};
pub use json::{
   FromJson,
   ToJson,
};
pub use plugin::Plugin;
pub use raw::velacord::api::{
   base::{
      Color,
      Icon,
      Id,
      Spot,
      Tint,
      Trouble,
      Verdict,
   },
   calls,
   lists,
   past,
   pattern,
   presence,
   replay,
   share,
   sound,
   travel,
   view,
};
pub use velacord_sdk_macros::{
   FromJson,
   Offers,
   Options,
   Tag,
   ToJson,
   plugin,
};
#[doc(hidden)] pub use wit_bindgen;

#[cfg(target_arch = "wasm32")]
#[global_allocator]
static MEMORY: talc::wasm::WasmDynamicTalc = talc::wasm::new_wasm_dynamic_allocator();
