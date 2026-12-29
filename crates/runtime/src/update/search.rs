use std::{
   collections::BTreeMap,
   env,
   sync::Mutex,
   thread,
};

use super::{
   Slot,
   Update,
   VERSION,
   begin,
   catalog::fetch_catalog,
   channel::{
      LoaderUpdates,
      channel,
   },
   install::{
      self,
      Report,
   },
   outdated,
   plugins_in_words,
   site::{
      self,
      Asset,
      DiscordLoader,
      Site,
   },
};
use crate::{
   Notice,
   repos,
   seal,
   shared::held,
   wasm,
};

const CHECKING: &str = "Checking for updates...";
const UNREACHABLE: &str = "Couldn't reach the update server right now. Velacord tries again later.";

struct Known {
   update:    Option<Update>,
   kept:      Option<DiscordLoader>,
   launchers: BTreeMap<String, u32>,
   shown:     Option<(Option<String>, Vec<String>)>,
}

static KNOWN: Mutex<Known> = Mutex::new(Known {
   update:    None,
   kept:      None,
   launchers: BTreeMap::new(),
   shown:     None,
});

#[must_use]
pub fn found() -> Option<Update> {
   held(&KNOWN).update.clone()
}

#[must_use]
pub fn kept_loader() -> Option<DiscordLoader> {
   held(&KNOWN).kept.clone()
}

#[must_use]
pub fn launcher_crcs() -> BTreeMap<String, u32> {
   held(&KNOWN).launchers.clone()
}

pub(super) fn forget() {
   held(&KNOWN).update = None;
}

pub(super) fn done_with(names: &[String]) {
   let mut known = held(&KNOWN);
   if let Some(update) = &mut known.update {
      update.drop_plugins(names);
   }
   known.update.take_if(|update| update.is_empty());
}

#[must_use]
pub fn test_build() -> bool {
   env::var_os("VELACORD_DEVTOOLS").is_some()
}

pub fn check_blocking() -> Result<Option<Update>, String> {
   let site = Site::fetch()?;
   let build = crate::platform().and_then(<dyn crate::Platform>::discord_build);
   let kept = build.and_then(|build| site.discord_loaders.get(&build).cloned());
   let updates = LoaderUpdates::here();
   let is_newer = site::is_newer(&site.loader, channel());
   let offers_loader = is_newer && kept.is_none() && !updates.are_off();
   let plugins_wait = kept.is_some() || (offers_loader && updates != LoaderUpdates::InApp);

   let mut update = Update {
      loader: offers_loader.then(|| site.loader.clone()),
      core_sums: site.core_sums.clone(),
      ..Update::default()
   };
   if !plugins_wait {
      let holds_back = is_newer && updates.are_off();
      find_plugins(&mut update, &site, holds_back);
   }
   let update = Some(update).filter(|update| !update.is_empty());

   let mut known = held(&KNOWN);
   known.update.clone_from(&update);
   known.kept = kept;
   known.launchers = site.launcher_crcs;
   drop(known);
   crate::refresh_settings();
   Ok(update)
}

fn find_plugins(update: &mut Update, site: &Site, holds_back: bool) {
   let mut sources = repos::sources();
   let mut added = Vec::new();
   let running = crate::plugins().into_iter().map(|plugin| plugin.name);
   for name in running.chain(crate::outdated().into_keys()) {
      if let Some(repo) = sources.remove(&name) {
         added.push((name, repo));
         continue;
      }
      let Some((asset, crc)) = newer_asset(site, &name) else {
         continue;
      };
      if !(holds_back && needs_newer_loader(&name, &asset)) {
         update.add(name, crc);
      }
   }
   for newer in repos::updates(&added) {
      update.origins.insert(newer.name.clone(), newer.download);
      update.add(newer.name, newer.crc);
   }
}

fn newer_asset(site: &Site, name: &str) -> Option<(Asset, u32)> {
   let asset = site.find(name)?;
   let crc = asset.crc?;
   let runs_another = crate::installed_crc(name).is_some_and(|installed| installed != crc);
   runs_another.then_some((asset, crc))
}

fn needs_newer_loader(name: &str, asset: &Asset) -> bool {
   let code = asset.download();
   match code.map(|code| wasm::min_velacord(&seal::open(code))) {
      Ok(min) => {
         let is_newer = min.as_deref().is_some_and(outdated);
         if is_newer {
            log::info!(
               "{name}'s update needs Velacord {min:?}, held back on this development build"
            );
         }
         is_newer
      },
      Err(error) => {
         log::info!("{name}'s update: {error}, held back on this development build");
         true
      },
   }
}

fn check() -> Result<Option<Update>, String> {
   let update = check_blocking();
   match &update {
      Ok(None) => log::info!("up to date ({VERSION})"),
      Err(error) => log::info!("update check: {error}"),
      Ok(Some(_)) => {},
   }
   update
}

fn announce(update: &Update) {
   let Update {
      loader, plugins, ..
   } = update;
   if test_build() {
      log::info!("update available, not shown on this test build: {loader:?}");
      return;
   }
   log::info!("update available: loader {loader:?}, plugins {plugins:?}");
   if let Some(platform) = crate::platform() {
      platform.notify(Notice::UpdateAvailable(update));
   }
}

fn announce_updated(plugins: &[String]) {
   if !plugins.is_empty()
      && let Some(platform) = crate::platform()
   {
      platform.notify(Notice::PluginsUpdated(plugins));
   }
}

fn end(slot: Slot, message: &str) {
   slot.finish(Some(message.to_owned()));
   crate::toast(message);
}

pub fn check_now() {
   fetch_catalog();
   if test_build() {
      crate::toast("This is a test build, so updates are off");
      return;
   }
   let Some(slot) = begin(CHECKING) else {
      log::info!("update check: already running");
      crate::toast("Update check already in progress...");
      return;
   };
   thread::spawn(move || {
      match check() {
         Ok(Some(update)) => {
            drop(slot);
            announce(&update);
         },
         Ok(None) => {
            let note = LoaderUpdates::here().development_note();
            let (line, toast) = up_to_date(note.as_deref());
            slot.finish(Some(line));
            crate::toast(toast);
         },
         Err(_) => end(slot, UNREACHABLE),
      }
   });
}

fn up_to_date(note: Option<&str>) -> (String, &'static str) {
   note.map_or_else(
      || {
         (
            format!("Velacord {VERSION} is up to date."),
            "Velacord is up to date",
         )
      },
      |note| {
         (
            format!("{note}. Plugins are up to date."),
            "Plugins are up to date",
         )
      },
   )
}

pub fn apply() {
   if test_build() {
      crate::toast(
         "This is a test build, so updates are off. They would replace newer local plugins",
      );
      return;
   }
   let Some(slot) = begin(CHECKING) else {
      log::info!("update apply: already running");
      crate::toast("Update already in progress...");
      return;
   };
   thread::spawn(move || {
      let update = check_blocking().unwrap_or_else(|error| {
         log::info!("update apply: {error}, using the last check");
         found()
      });
      match &update {
         Some(update) => apply_found(slot, update),
         None => {
            log::info!("update apply: up to date ({VERSION})");
            drop(slot);
            crate::toast("Velacord is up to date");
         },
      }
   });
}

fn apply_found(slot: Slot, update: &Update) {
   if let Some((version, platform)) = update.loader.as_ref().zip(crate::platform()) {
      if platform.loader_updates() == LoaderUpdates::InApp {
         platform.update_loader(slot, version, update);
      } else {
         let hint = platform.loader_update_hint();
         end(slot, &format!("Velacord {version} is available, {hint}."));
      }
      return;
   }
   slot.step(format!(
      "Updating {}...",
      plugins_in_words(update.plugins.len())
   ));
   let report = install::install_all(update, &update.plugins, install::ask);
   let (failed, declined) = in_words(&report);
   if let Some(failed) = &failed {
      crate::toast(failed);
   }
   let lines = failed.into_iter().chain(declined).collect::<Vec<_>>();
   slot.finish((!lines.is_empty()).then(|| lines.join(". ")));
   announce_updated(&report.updated);
}

fn in_words(report: &Report) -> (Option<String>, Option<String>) {
   let names = |names: &[String]| (!names.is_empty()).then(|| names.join(", "));
   let failed = names(&report.failed)
      .map(|names| format!("Couldn't update {names} right now. Velacord tries again later."));
   let declined = names(&report.declined);
   let declined = declined.map(|names| format!("Kept the current {names}, Update asks again"));
   (failed, declined)
}

pub fn check_and_update() {
   if test_build() {
      return;
   }
   let Some(slot) = begin(CHECKING) else {
      log::info!("update check: already running");
      return;
   };
   let Ok(Some(update)) = check() else {
      return;
   };
   let mut updated = Vec::new();
   let ours = update.official().collect::<Vec<_>>();
   if !ours.is_empty() {
      slot.step(format!("Updating {}...", plugins_in_words(ours.len())));
      updated = install::install_all(&update, ours, |_, _| false).updated;
   }
   drop(slot);
   if !updated.is_empty() {
      log::info!("updated on its own: {updated:?}");
      announce_updated(&updated);
   }
   if let Some(update) = found().filter(is_news) {
      announce(&update);
   }
}

fn is_news(update: &Update) -> bool {
   let now = Some((update.loader.clone(), update.plugins.clone()));
   let mut known = held(&KNOWN);
   let is_news = known.shown != now;
   known.shown = now;
   is_news
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn an_update_is_found_until_every_plugin_is_done() {
      let mut update = Update::default();
      assert!(update.is_empty());
      update.add("a".to_owned(), 1);
      update.add("b".to_owned(), 2);
      held(&KNOWN).update = Some(update);
      done_with(&["a".to_owned(), "c".to_owned()]);
      let left = found().unwrap();
      assert_eq!(left.plugins, ["b"]);
      assert!(!left.plugin_sums.contains_key("a"));
      done_with(&["b".to_owned()]);
      assert!(found().is_none());
   }

   #[test]
   fn the_result_names_what_failed_and_what_was_declined() {
      let names = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect();
      let report = Report {
         updated:  names(&["x"]),
         failed:   names(&["A", "B"]),
         declined: names(&["c"]),
      };
      let (failed, declined) = in_words(&report);
      let expected = "Couldn't update A, B right now. Velacord tries again later.";
      assert_eq!(failed.as_deref(), Some(expected));
      assert_eq!(
         declined.as_deref(),
         Some("Kept the current c, Update asks again")
      );
      assert_eq!(in_words(&Report::default()), (None, None));
      assert_eq!(plugins_in_words(1), "1 plugin");
      assert_eq!(plugins_in_words(2), "2 plugins");
   }
}
