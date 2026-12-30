mod catalog;
mod changes;
mod channel;
mod install;
mod progress;
mod search;
mod site;
mod staged;

use std::collections::BTreeMap;

pub(crate) use self::site::Site;
pub use self::{
   catalog::{
      Catalog,
      CatalogPlugin,
      bring_catalog,
      catalog,
      install_by_name,
      install_from_catalog,
      refresh_catalog,
   },
   changes::{
      ChangedPart,
      Changes,
      changes,
   },
   channel::{
      Channel,
      CoreUpdates,
      builds_listed_in,
      channel,
      choose_channel,
   },
   progress::{
      Slot,
      begin,
      busy,
      status,
   },
   search::{
      apply,
      check_and_update,
      core_that_stays,
      found,
      launcher_crcs,
      look_and_wait,
      look_right_now,
      test_build,
   },
   site::{
      CoreForDiscord,
      download_core,
      load_released,
      load_verified,
   },
   staged::{
      drop_ready,
      lay_plugins_ready,
      take_ready,
   },
};
use crate::repos::Download;

pub const VERSION: &str = env!("PHOENIX_VERSION");

#[used]
static MARKER: &str = concat!("phoenix-version:", env!("PHOENIX_VERSION"), ";");

#[derive(Clone, Default)]
pub struct Update {
   pub loader:      Option<String>,
   pub core_sums:   BTreeMap<String, u32>,
   pub plugins:     Vec<String>,
   pub plugin_sums: BTreeMap<String, u32>,
   pub origins:     BTreeMap<String, Download>,
}

impl Update {
   const fn is_empty(&self) -> bool {
      self.loader.is_none() && self.plugins.is_empty()
   }

   fn add(&mut self, name: String, crc: u32) {
      self.plugin_sums.insert(name.clone(), crc);
      self.plugins.push(name);
   }

   fn drop_plugins(&mut self, names: &[String]) {
      let stays = |name: &String| !names.contains(name);
      self.plugins.retain(stays);
      self.plugin_sums.retain(|name, _| stays(name));
      self.origins.retain(|name, _| stays(name));
   }

   fn official(&self) -> impl Iterator<Item = &String> {
      let names = self.plugins.iter();
      names.filter(|name| !self.origins.contains_key(*name))
   }
}

#[must_use]
pub fn outdated(min_velacord: &str) -> bool {
   VERSION != "0" && min_velacord > VERSION
}

fn plugins_in_words(count: usize) -> String {
   let ending = if count == 1 { "" } else { "s" };
   format!("{count} plugin{ending}")
}
