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
   catalog::bring_catalog,
   channel::{
      CoreUpdates,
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
      CoreForDiscord,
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

const CHECKING: &str = "Looking for updates...";
const UNREACHABLE: &str = "Couldn't reach the update server right now. Velacord tries again later.";

struct Known {
   update:    Option<Update>,
   kept:      Option<CoreForDiscord>,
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
pub fn core_that_stays() -> Option<CoreForDiscord> {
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

pub fn look_and_wait() -> Result<Option<Update>, String> {
   let site = Site::fetch()?;
   let build = crate::platform().and_then(<dyn crate::Platform>::build_of_discord);
   let kept = build.and_then(|build| site.discord_loaders.get(&build).cloned());
   let updates = CoreUpdates::here();
   let is_newer = site::is_newer(&site.loader, channel());
   let offers_loader = is_newer && kept.is_none() && !updates.are_off();
   let plugins_wait = kept.is_some() || (offers_loader && updates != CoreUpdates::InsideDiscord);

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
   crate::redraw_settings();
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
      if !(holds_back && wants_newer_core(&name, &asset)) {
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

fn wants_newer_core(name: &str, asset: &Asset) -> bool {
   let why = match asset.download() {
      Err(error) => format!(": {error}"),
      Ok(code) => {
         let min = wasm::min_velacord(&seal::open(code));
         if !min.as_deref().is_some_and(outdated) {
            return false;
         }
         format!(" needs Velacord {min:?}")
      },
   };
   log::info!("updates: {name}{why}, a development build doesn't take it");
   true
}

fn check() -> Result<Option<Update>, String> {
   let update = look_and_wait();
   match &update {
      Ok(None) => log::info!("nothing newer than {VERSION}"),
      Err(error) => log::info!("trouble with looking for updates: {error}"),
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
   log::info!("updates: loader {loader:?} and plugins {plugins:?}");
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

fn start(what: &str, busy: &str, work: impl FnOnce(Slot) + Send + 'static) {
   if let Some(slot) = begin(CHECKING) {
      thread::spawn(|| work(slot));
   } else {
      log::info!("updates: {what} is busy already");
      crate::toast(busy);
   }
}

pub fn look_right_now() {
   bring_catalog();
   if test_build() {
      crate::toast("This is a test build, so updates are off");
      return;
   }
   start(
      "check",
      "Velacord is looking for updates already...",
      |slot| {
         let Ok(update) = check() else {
            return end(slot, UNREACHABLE);
         };
         if let Some(update) = update {
            drop(slot);
            return announce(&update);
         }
         let note = CoreUpdates::here().note_for_developers();
         let (line, toast) = up_to_date(note.as_deref());
         slot.finish(Some(line));
         crate::toast(toast);
      },
   );
}

fn up_to_date(note: Option<&str>) -> (String, &'static str) {
   note.map_or_else(
      || {
         (
            format!("You have the newest Velacord, {VERSION}."),
            "You have the newest Velacord",
         )
      },
      |note| {
         (
            format!("{note}. Your plugins are the newest ones."),
            "Your plugins are the newest ones",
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
   start("apply", "Velacord is updating already...", |slot| {
      let update = look_and_wait().unwrap_or_else(|error| {
         log::info!("updates: {error}, so what was found before is used");
         found()
      });
      match &update {
         Some(update) => install_found(slot, update),
         None => {
            log::info!("updates: nothing newer than {VERSION} to install");
            drop(slot);
            crate::toast("You have the newest Velacord");
         },
      }
   });
}

fn install_found(slot: Slot, update: &Update) {
   if let Some((version, platform)) = update.loader.as_ref().zip(crate::platform()) {
      if platform.core_updates() == CoreUpdates::InsideDiscord {
         platform.renew_core(slot, version, update);
      } else {
         let hint = platform.hint_on_core_update();
         end(slot, &format!("There's a new Velacord, {version}: {hint}."));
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
   let declined =
      declined.map(|names| format!("{names} stayed as before, the next update asks you again"));
   (failed, declined)
}

pub fn check_and_update() {
   if test_build() {
      return;
   }
   let Some(slot) = begin(CHECKING) else {
      log::info!("updates: a check is busy already");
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
         Some("c stayed as before, the next update asks you again")
      );
      assert_eq!(in_words(&Report::default()), (None, None));
      assert_eq!(plugins_in_words(1), "1 plugin");
      assert_eq!(plugins_in_words(2), "2 plugins");
   }
}
