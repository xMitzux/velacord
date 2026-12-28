use std::ffi::c_void;

mod actions;
mod catalog;
pub mod chrome;
mod commands;
mod div;
mod general;
pub mod hosted;
mod markup;
mod page;
mod people;
mod pictures;
mod pieces;
mod plugin_page;
mod plugins;
mod raw;
mod seen;
mod select;
pub mod style;
mod themes;
mod toolkit;
mod view;
mod words;

pub use actions::Kept;
pub use div::*;
pub use pictures::*;
pub use pieces::*;
pub use raw::*;
pub use select::*;
pub use style::Style;
pub use toolkit::*;
pub use view::*;

use self::actions::{
   ACTIONS,
   Click,
};

const RELEASE: &str = env!("CARGO_PKG_VERSION");

pub fn render_velacord_page(
   place: *mut RawAnyElement,
   window: *mut c_void,
   app: *mut c_void,
) -> bool {
   let Some(kit) = toolkit::toolkit() else {
      return false;
   };
   ACTIONS.forget_all();
   let plugins = phoenix_runtime::plugins();
   let ui = chrome::Ui::new(kit);
   page::render(&ui, &plugins, place, Click { window, app });
   true
}
