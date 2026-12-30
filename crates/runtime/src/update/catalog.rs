use std::{
   sync::Mutex,
   thread,
   time::Duration,
};

use serde::{
   Deserialize,
   Serialize,
};

use super::{
   channel::channel,
   search,
   site::Site,
};
use crate::{
   Error,
   PluginSystems,
   fetch,
   installer::Installed,
   repos::{
      self,
      Download,
   },
   shared::held,
};

const PAUSES: [u64; 3] = [2, 5, 15];

static CATALOG: Mutex<Catalog> = Mutex::new(Catalog::Unasked);

#[derive(Clone, Deserialize, Serialize)]
pub struct CatalogPlugin {
   pub name:        String,
   pub description: String,
   #[serde(default)]
   pub warning:     Option<String>,
   #[serde(default, skip_serializing_if = "Option::is_none")]
   pub risk:        Option<String>,
   #[serde(default, skip_serializing_if = "PluginSystems::unrestricted")]
   pub platform:    PluginSystems,
   #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
   pub repo:        Option<String>,
   #[serde(skip)]
   pub download:    Option<Download>,
}

#[derive(Clone)]
pub enum Catalog {
   Unasked,
   Loading,
   Loaded(Vec<CatalogPlugin>),
   Failed(String),
}

#[must_use]
pub fn catalog() -> Catalog {
   held(&CATALOG).clone()
}

pub(super) fn forget() {
   *held(&CATALOG) = Catalog::Unasked;
}

pub fn refresh_catalog() {
   if matches!(catalog(), Catalog::Loaded(_)) {
      forget();
   }
   bring_catalog();
}

pub fn bring_catalog() {
   let mut catalog = held(&CATALOG);
   if matches!(*catalog, Catalog::Loading | Catalog::Loaded(_)) {
      return;
   }
   *catalog = Catalog::Loading;
   drop(catalog);
   thread::spawn(|| {
      let loaded = try_again(&PAUSES.map(Duration::from_secs), load);
      if let Err(error) = &loaded {
         log::info!("trouble with the plugin list: {error}");
      }
      *held(&CATALOG) = loaded.map_or_else(Catalog::Failed, Catalog::Loaded);
      crate::redraw_settings();
   });
}

fn load() -> Result<Vec<CatalogPlugin>, String> {
   let list = fetch::get(&format!("{}plugins/index.json", channel().assets()));
   let list = list.map_err(|error| error.to_string())?;
   serde_json::from_slice(&list).map_err(|error| error.to_string())
}

fn try_again<T>(
   pauses: &[Duration],
   mut attempt: impl FnMut() -> Result<T, String>,
) -> Result<T, String> {
   for pause in pauses {
      match attempt() {
         Ok(done) => return Ok(done),
         Err(error) => log::info!("plugin list: {error}, trying again"),
      }
      thread::sleep(*pause);
   }
   attempt()
}

pub(super) fn note_on(name: &str) -> Option<String> {
   let listed = match catalog() {
      Catalog::Loaded(listed) => listed,
      _ => load().ok()?,
   };
   let plugin = listed.into_iter().find(|plugin| plugin.name == name)?;
   plugin.warning.filter(|note| !note.is_empty())
}

pub fn install_by_name(name: &str) -> Result<Installed, Error> {
   if let Some(version) = search::found().and_then(|update| update.loader) {
      let problem =
         format!("the plugins on the site need Velacord {version}, so update that first");
      return Err(problem.into());
   }
   let site = Site::fetch()?;
   let asset = site.find(name);
   let code = asset
      .ok_or_else(|| format!("the catalog doesn't have {name}"))?
      .download()?;
   crate::add_verified(name.to_owned(), code, None)
}

pub fn install_from_catalog(item: &CatalogPlugin) -> Result<Installed, Error> {
   if let Some((repo, download)) = item.repo.as_ref().zip(item.download.as_ref()) {
      return repos::install(repo, &item.name, download);
   }
   install_by_name(&item.name)
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn the_list_is_asked_for_again_until_it_comes() {
      let ask = |comes_at: usize| {
         let mut asked = 0;
         let list = try_again(&[Duration::ZERO; 3], || {
            asked += 1;
            (asked == comes_at).then_some(asked).ok_or_else(String::new)
         });
         (list.ok(), asked)
      };
      assert_eq!(ask(1), (Some(1), 1));
      assert_eq!(ask(4), (Some(4), 4));
      assert_eq!(ask(5), (None, 4));
   }
}
