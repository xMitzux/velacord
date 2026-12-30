use std::fmt::{
   Debug,
   LowerHex,
};

use super::{
   emoji_check,
   fetch_of_media,
   gate_of_access,
   menu,
   spotify,
   staff,
};
use crate::{
   Found,
   index::CodeMap,
};

mod desktop;
mod details;

pub use self::desktop::LOCATORS;

pub struct Locator {
   pub name: &'static str,
   pub run:  for<'ix> fn(&'ix CodeMap<'ix>) -> Found<String>,
}

const fn find(name: &'static str, run: for<'ix> fn(&'ix CodeMap<'ix>) -> Found<String>) -> Locator {
   Locator { name, run }
}

fn shown(found: Found<impl Debug>) -> Found<String> {
   found.map(|found| format!("{found:x?}"))
}

fn hex(found: Found<impl LowerHex>) -> Found<String> {
   found.map(|found| format!("{found:#x}"))
}

const GATE_OF_ACCESS: Locator = find("access: gate", |ix| shown(gate_of_access(ix)));
const FETCH_OF_MEDIA: Locator = find("requests: media", |ix| shown(fetch_of_media(ix)));
const SPOTIFY_PAUSE: Locator = find("spotify: pause", |ix| shown(spotify::pauses_by_itself(ix)));
const SPOTIFY_IDLE: Locator = find("spotify: idle", |ix| shown(spotify::activity_when_idle(ix)));
const SUBMENU: Locator = find("menu: one inside another", |ix| shown(menu::submenu(ix)));
const STAFF_FLAG: Locator = find("access: staff", |ix| Ok(staff::staff(ix)?.to_string()));
const EMOJI_CHECK: Locator = find("access: emoji", |ix| {
   let check = emoji_check(ix)?;
   let place = format!("{:#x}, intention +{:#x}", check.func, check.wants);
   Ok(match (check.context, check.args) {
      (1, 2) => place,
      (context, args) => format!("{place}, the context is argument {context} of {args}"),
   })
});
