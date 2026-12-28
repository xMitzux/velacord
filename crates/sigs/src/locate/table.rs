use std::fmt::{
   Debug,
   LowerHex,
};

use super::{
   access_gate,
   emoji_check,
   media_fetch,
   menu,
   spotify,
   staff,
};
use crate::{
   Found,
   index::Index,
};

#[cfg(desktop_locators)] mod desktop;
#[cfg(desktop_locators)] mod details;

#[cfg(desktop_locators)] pub use self::desktop::LOCATORS;

pub struct Locator {
   pub name: &'static str,
   pub run:  for<'ix> fn(&'ix Index<'ix>) -> Found<String>,
}

const fn find(name: &'static str, run: for<'ix> fn(&'ix Index<'ix>) -> Found<String>) -> Locator {
   Locator { name, run }
}

fn shown(found: Found<impl Debug>) -> Found<String> {
   found.map(|found| format!("{found:x?}"))
}

fn hex(found: Found<impl LowerHex>) -> Found<String> {
   found.map(|found| format!("{found:#x}"))
}

const ACCESS_GATE: Locator = find("access gate", |ix| shown(access_gate(ix)));
const MEDIA_FETCH: Locator = find("media fetch", |ix| shown(media_fetch(ix)));
const SPOTIFY_PAUSE: Locator = find("spotify auto pause", |ix| shown(spotify::auto_pause(ix)));
const SPOTIFY_IDLE: Locator = find("spotify idle activity", |ix| {
   shown(spotify::idle_activity(ix))
});
const SUBMENU: Locator = find("menu submenu", |ix| shown(menu::submenu(ix)));
const STAFF_FLAG: Locator = find("staff flag", |ix| Ok(staff::staff(ix)?.to_string()));
const EMOJI_CHECK: Locator = find("emoji check", |ix| {
   let check = emoji_check(ix)?;
   let place = format!("{:#x}, intention +{:#x}", check.func, check.intention);
   Ok(match (check.context, check.args) {
      (1, 2) => place,
      (context, args) => format!("{place}, context arg {context}, {args} args"),
   })
});

#[cfg(not(desktop_locators))]
pub const LOCATORS: &[Locator] = &[
   ACCESS_GATE,
   MEDIA_FETCH,
   SPOTIFY_PAUSE,
   SPOTIFY_IDLE,
   SUBMENU,
   STAFF_FLAG,
   EMOJI_CHECK,
];
