extern crate self as velacord_sdk;

#[doc(hidden)] pub mod guest;
#[doc(hidden)] pub mod raw;

pub mod app;
pub mod build;
pub mod chance;
pub mod chat;
pub mod clock;
pub mod coding;
pub mod commands;
pub mod data;
pub mod desktop;
pub mod emoji;
pub mod events;
pub mod glass;
mod fixture;
pub mod friends;
pub mod history;
mod hold;
pub mod json;
mod keys;
pub mod links;
pub mod lock;
pub mod looks;
pub mod marks;
pub mod menus;
pub mod names;
pub mod options;
pub mod page;
pub mod past;
mod plugin;
pub mod proto;
pub mod recent;
pub mod rest;
pub mod rights;
pub mod screen;
pub mod since;
pub mod sites;
pub mod status;
pub mod store;
pub mod tone;
mod trouble;
pub mod tweaks;
pub mod typing;
pub mod voice;
pub mod web;
pub mod wire;
pub mod wording;

pub use data::{
   Message,
   Tree,
};
pub use hold::{
   Hold,
   stay,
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
   Tag,
   ToJson,
   memory,
   options,
   plugin,
};
#[doc(hidden)] pub use wit_bindgen;

#[cfg(target_arch = "wasm32")]
#[global_allocator]
static MEMORY: talc::wasm::WasmDynamicTalc = talc::wasm::new_wasm_dynamic_allocator();
