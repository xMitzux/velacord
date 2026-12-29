use std::{
   sync::Mutex,
   thread,
};

use phoenix_runtime::{
   fetch::{
      self,
      Request,
   },
   refresh_settings,
};
use phoenix_ui_desktop::toast;
use serde::Deserialize;

use super::{
   DiscordRelease,
   State,
   begin,
   canceled,
   look,
   package,
   set,
};
use crate::{
   discord_pins::{
      self,
      parts,
   },
   switches::locked,
};

const SYSTEM: &str = if cfg!(windows) { "win" } else { "linux" };
const MACHINE: &str = if cfg!(target_arch = "aarch64") {
   "arm64"
} else {
   "x64"
};
const HOST: &str = ".dl2.discordapp.net";
const PACKAGES: &str = "/distro/phoenix/";
const MOST_BYTES: u64 = 1 << 30;

static KNOWN: Mutex<CatalogState> = Mutex::new(CatalogState::Unchecked);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogBuild {
   size:        Option<u64>,
   sha256:      Option<String>,
   pub url:     String,
   pub version: String,
   pub channel: String,
   pub label:   String,
}

#[derive(Clone)]
pub struct BuildCatalog {
   pub entries: Vec<CatalogBuild>,
}

#[derive(Clone)]
pub enum CatalogState {
   Unchecked,
   Loading,
   Loaded {
      catalog:  BuildCatalog,
      selected: usize,
   },
}

impl CatalogState {
   fn selected(&self) -> Option<&CatalogBuild> {
      match self {
         Self::Loaded { catalog, selected } => catalog.entries.get(*selected),
         Self::Unchecked | Self::Loading => None,
      }
   }
}

pub fn manifests() -> CatalogState {
   locked(&KNOWN).clone()
}

pub fn known_manifests() -> Vec<CatalogBuild> {
   match manifests() {
      CatalogState::Loaded { catalog, .. } => catalog.entries,
      CatalogState::Unchecked | CatalogState::Loading => Vec::new(),
   }
}

pub fn refresh_manifests() {
   let chosen = {
      let mut known = locked(&KNOWN);
      if matches!(*known, CatalogState::Loading) {
         return;
      }
      let chosen = known.selected().map(|entry| entry.url.clone());
      *known = CatalogState::Loading;
      chosen
   };
   refresh_settings();
   thread::spawn(move || {
      let entries = fetch_all();
      let place = entries
         .iter()
         .position(|entry| Some(&entry.url) == chosen.as_ref());
      *locked(&KNOWN) = CatalogState::Loaded {
         catalog:  BuildCatalog { entries },
         selected: place.unwrap_or(0),
      };
      refresh_settings();
   });
}

pub fn select_manifest(index: usize) {
   if let CatalogState::Loaded { catalog, selected } = &mut *locked(&KNOWN)
      && index < catalog.entries.len()
   {
      *selected = index;
   }
   refresh_settings();
}

pub fn install_selected_manifest() {
   let chosen = locked(&KNOWN).selected().cloned();
   match chosen {
      Some(entry) => install_manifest(entry),
      None => toast("No manifest build is selected."),
   }
}

#[derive(Clone, Copy)]
enum Branch {
   Canary,
   Development,
   Ptb,
   Stable,
}

impl Branch {
   const ALL: [Self; 4] = [Self::Canary, Self::Development, Self::Ptb, Self::Stable];

   const fn name(self) -> &'static str {
      match self {
         Self::Canary => "canary",
         Self::Development => "development",
         Self::Ptb => "ptb",
         Self::Stable => "stable",
      }
   }

   fn named(name: &str) -> Option<Self> {
      let name = if name == "dev" { "development" } else { name };
      Self::ALL.into_iter().find(|branch| branch.name() == name)
   }

   fn package(self, version: &str) -> String {
      let name = self.name();
      format!("https://{name}{HOST}{PACKAGES}{name}/{SYSTEM}/{MACHINE}/{version}/full.distro")
   }

   fn fetch(self) -> Result<Vec<CatalogBuild>, String> {
      let list = fetch::get(&format!(
         "https://discord.com/api/updates/distributions/phoenix/manifests/latest?channel={}&\
          platform={SYSTEM}&arch={MACHINE}",
         self.name()
      ));
      self.read(&list.map_err(|err| err.to_string())?)
   }

   fn entry(self, version: String, note: &str) -> CatalogBuild {
      let name = self.name();
      CatalogBuild {
         label: format!("{name} {version}{note}"),
         channel: name.to_owned(),
         url: self.package(&version),
         version,
         sha256: None,
         size: None,
      }
   }

   fn read(self, list: &[u8]) -> Result<Vec<CatalogBuild>, String> {
      #[derive(Deserialize)]
      struct List {
         full:   Newest,
         #[serde(default)]
         deltas: Vec<Older>,
      }

      #[derive(Deserialize)]
      struct Newest {
         host_version:   Vec<u32>,
         package_sha256: String,
         url:            String,
      }

      #[derive(Deserialize)]
      struct Older {
         host_version: Vec<u32>,
      }

      let List { full, deltas } = serde_json::from_slice(list).map_err(|err| err.to_string())?;
      let newest = dotted(&full.host_version).ok_or("manifest has an empty host_version")?;
      if !is_discords(&full.url) {
         return Err("manifest listed an unexpected package URL".to_owned());
      }
      let mut entries = vec![CatalogBuild {
         url: full.url,
         sha256: Some(full.package_sha256),
         ..self.entry(newest, " (latest)")
      }];
      for version in deltas
         .iter()
         .filter_map(|older| dotted(&older.host_version))
      {
         if entries.iter().all(|entry| entry.version != version) {
            entries.push(self.entry(version, " (manifest delta)"));
         }
      }
      Ok(entries)
   }
}

fn dotted(numbers: &[u32]) -> Option<String> {
   let numbers = Vec::from_iter(numbers.iter().map(u32::to_string));
   (!numbers.is_empty()).then(|| numbers.join("."))
}

fn fetch_all() -> Vec<CatalogBuild> {
   thread::scope(|scope| {
      let lists = Branch::ALL.map(|branch| (branch, scope.spawn(move || branch.fetch())));
      let pinned = scope.spawn(fetch_pinned);
      let mut entries = Vec::new();
      for (branch, list) in lists {
         match list.join() {
            Ok(Ok(list)) => entries.extend(list),
            Ok(Err(err)) => log::info!("discord manifest {}: {err}", branch.name()),
            Err(_) => log::info!("discord manifest {}: the worker panicked", branch.name()),
         }
      }
      match pinned.join() {
         Ok(Ok(pinned)) => entries.extend(pinned),
         Ok(Err(err)) => log::warn!("discord manifest discord.json: {err}"),
         Err(_) => log::warn!("discord manifest discord.json: the worker panicked"),
      }
      entries
   })
}

fn fetch_pinned() -> Result<Option<CatalogBuild>, String> {
   let pin = discord_pins::fetch()?.pin;
   Ok(pin.map(|pin| {
      CatalogBuild {
         label:   format!("Pinned {} (Velacord supported)", pin.version),
         channel: "pinned".to_owned(),
         version: pin.version,
         url:     pin.url,
         sha256:  Some(pin.sha256),
         size:    Some(pin.size),
      }
   }))
}

pub fn parse_custom_manifest(typed: &str, known: &[CatalogBuild]) -> Result<CatalogBuild, String> {
   let typed = typed.trim();
   if typed.is_empty() {
      return Err("Enter '<channel> <version>', e.g. 'canary 2.0.100809'.".to_owned());
   }
   let between = |letter: char| letter.is_whitespace() || matches!(letter, '/' | ':');
   let (channel, version) = typed.split_once(between).unwrap_or(("dev", typed));
   let channel = channel.to_ascii_lowercase();
   let Some(branch) = Branch::named(&channel) else {
      return Err(format!(
         "Unknown channel '{channel}'. Use canary, development, ptb, or stable."
      ));
   };
   let version = version.trim();
   if parts(version).is_none() {
      return Err(format!(
         "Invalid version '{version}'. Use a dotted version like 2.0.100809 or 2.0.1."
      ));
   }
   let entry = branch.entry(version.to_owned(), "");
   let mut known = known.iter();
   let same = known.find(|known| known.url.eq_ignore_ascii_case(&entry.url));
   Ok(same.cloned().unwrap_or(entry))
}

pub fn install_manifest(entry: CatalogBuild) {
   if !begin(State::Checking) {
      toast("A Discord download is already in progress.");
      return;
   }
   refresh_settings();
   thread::spawn(move || {
      set(match install(entry) {
         Ok(label) => State::Ready(label),
         Err(_) if canceled() => look(),
         Err(err) => {
            log::warn!("discord manifest install: {err}");
            State::Failed(err)
         },
      });
   });
}

fn install(entry: CatalogBuild) -> Result<String, String> {
   if !is_discords(&entry.url) {
      return Err("Discord package URL is outside Discord's distro host".to_owned());
   }
   let size = entry.size.map_or_else(|| size_of(&entry), Ok)?;
   let new_discord = DiscordRelease {
      switch: None,
      manual: true,
      size,
      sha256: entry.sha256,
      url: entry.url,
      label: entry.label,
      version: entry.version,
   };
   set(State::starting(new_discord.clone()));
   package::stage(&new_discord)?;
   Ok(new_discord.label)
}

fn size_of(entry: &CatalogBuild) -> Result<u64, String> {
   let label = &entry.label;
   let answer = fetch::send(&Request {
      method:    "HEAD".to_owned(),
      url:       entry.url.clone(),
      headers:   Vec::new(),
      body:      None,
      redirects: true,
   });
   let answer = answer.map_err(|err| format!("Checking {label}: {err}"))?;
   if !matches!(answer.status, 200..300) {
      return Err(format!(
         "{label} is not available on Discord's servers (HTTP {})",
         answer.status
      ));
   }
   told_size(&answer.headers)
      .ok_or_else(|| format!("Discord did not report a package size for {label}"))
      .and_then(|size| {
         let fits = is_plausible(size).then_some(size);
         fits.ok_or_else(|| format!("Discord reported an invalid package size ({size} bytes)"))
      })
}

fn told_size(headers: &[(String, String)]) -> Option<u64> {
   let mut headers = headers.iter();
   let (_, size) = headers.find(|(name, _)| name.eq_ignore_ascii_case("content-length"))?;
   size.trim().parse().ok()
}

const fn is_plausible(size: u64) -> bool {
   0 < size && size <= MOST_BYTES
}

pub fn fits_here(new_discord: &DiscordRelease) -> Result<(), String> {
   if !is_discords(&new_discord.url) || !is_plausible(new_discord.size) {
      return Err("Discord package URL or size is invalid".to_owned());
   }
   if !new_discord.url.contains(&format!("/{SYSTEM}/{MACHINE}/")) {
      return Err(format!(
         "{} isn't a build for this computer",
         new_discord.label
      ));
   }
   Ok(())
}

fn is_discords(url: &str) -> bool {
   let own = discord_pins::local_origin();
   if let Some(path) = own.and_then(|own| url.strip_prefix(&own)) {
      return path.starts_with(PACKAGES);
   }
   let Some(address) = url.strip_prefix("https://") else {
      return false;
   };
   let (host, path) = address.split_at(address.find('/').unwrap_or(address.len()));
   host.ends_with(HOST) && path.starts_with(PACKAGES)
}

#[cfg(test)]
mod tests {
   use super::*;

   fn listed(version: &str) -> Vec<CatalogBuild> {
      vec![CatalogBuild {
         sha256: Some("hash".to_owned()),
         size: Some(123),
         ..Branch::Canary.entry(version.to_owned(), " (latest)")
      }]
   }

   #[test]
   fn a_list_names_the_newest_build_and_older_ones() {
      let list = format!(
         r#"{{
            "full": {{ "host_version": [2, 0, 8], "package_sha256": "hash", "url": "{}" }},
            "deltas": [
               {{ "host_version": [2, 0, 8] }},
               {{ "host_version": [] }},
               {{ "host_version": [2, 0, 7], "more": 1 }},
               {{ "host_version": [2, 0, 7] }}
            ]
         }}"#,
         Branch::Ptb.package("2.0.8")
      );
      let entries = Branch::Ptb.read(list.as_bytes()).unwrap();
      let labels = Vec::from_iter(entries.iter().map(|entry| entry.label.as_str()));
      assert_eq!(labels, ["ptb 2.0.8 (latest)", "ptb 2.0.7 (manifest delta)"]);
      assert_eq!(entries[0].sha256.as_deref(), Some("hash"));
      assert_eq!(entries[1].sha256, None);
      assert_eq!(entries[1].url, Branch::Ptb.package("2.0.7"));
   }

   #[test]
   fn a_list_with_a_foreign_package_is_refused() {
      let list = |version: &str, url: &str| {
         let list = format!(
            r#"{{ "full": {{ "host_version": [{version}], "package_sha256": "", "url": "{url}" }} }}"#
         );
         Branch::Stable.read(list.as_bytes()).unwrap_err()
      };
      assert_eq!(
         list("2", "https://example.com/distro/phoenix/a"),
         "manifest listed an unexpected package URL"
      );
      assert_eq!(list("", "https://a"), "manifest has an empty host_version");
   }

   #[test]
   fn packages_come_from_discord_only() {
      for (url, allowed) in [
         (
            "https://canary.dl2.discordapp.net/distro/phoenix/canary/win/x64/2/full.distro",
            true,
         ),
         (
            "http://canary.dl2.discordapp.net/distro/phoenix/canary/a",
            false,
         ),
         ("https://canary.dl2.discordapp.net/other/file", false),
         ("https://canary.dl2.discordapp.net", false),
         ("https://example.com/distro/phoenix/canary/a", false),
         (
            "https://example.com/.dl2.discordapp.net/distro/phoenix/a",
            false,
         ),
         (
            "https://canary.dl2.discordapp.net.evil.com/distro/phoenix/a",
            false,
         ),
      ] {
         assert_eq!(is_discords(url), allowed, "{url}");
      }
   }

   #[test]
   fn a_typed_build_becomes_a_package() {
      for (typed, branch, version) in [
         ("canary 2.0.9", Branch::Canary, "2.0.9"),
         ("  Dev/2.0.1 ", Branch::Development, "2.0.1"),
         ("development:  2.0.1", Branch::Development, "2.0.1"),
         ("stable\t3", Branch::Stable, "3"),
         ("2.0.5", Branch::Development, "2.0.5"),
      ] {
         let entry = parse_custom_manifest(typed, &[]).unwrap();
         assert_eq!(entry, branch.entry(version.to_owned(), ""), "{typed}");
      }
      for (typed, why) in [
         ("  ", "Enter '<channel> <version>'"),
         ("Beta 2.0.1", "Unknown channel 'beta'."),
         ("canary ../2.0.1", "Invalid version '../2.0.1'."),
         ("canary ", "Invalid version 'canary'."),
         ("canary 2.0.", "Invalid version '2.0.'."),
      ] {
         let err = parse_custom_manifest(typed, &[]).unwrap_err();
         assert!(err.starts_with(why), "{typed}: {err}");
      }
   }

   #[test]
   fn a_typed_build_that_is_listed_keeps_its_hash() {
      let known = listed("2.0.9");
      assert_eq!(
         parse_custom_manifest("canary 2.0.9", &known),
         Ok(known[0].clone())
      );
      let other = parse_custom_manifest("canary 2.0.8", &known).unwrap();
      assert_eq!((other.sha256, other.size), (None, None));
   }

   #[test]
   fn the_size_has_to_make_sense() {
      let header = |name: &str, value: &str| vec![(name.to_owned(), value.to_owned())];
      assert_eq!(told_size(&header("Content-Length", " 12 ")), Some(12));
      assert_eq!(told_size(&header("Content-Length", "many")), None);
      assert_eq!(told_size(&header("Content-Type", "12")), None);
      assert!(is_plausible(1) && is_plausible(MOST_BYTES));
      assert!(!is_plausible(0) && !is_plausible(MOST_BYTES + 1));
   }

   #[test]
   fn a_package_for_another_computer_is_refused() {
      let here = DiscordRelease {
         version: "2".to_owned(),
         label:   "a build".to_owned(),
         url:     Branch::Stable.package("2"),
         sha256:  None,
         size:    9,
         manual:  true,
         switch:  None,
      };
      assert_eq!(fits_here(&here), Ok(()));
      let mut other = here.clone();
      other.url = here.url.replace(&format!("/{SYSTEM}/"), "/amiga/");
      assert_eq!(
         fits_here(&other).unwrap_err(),
         "a build isn't a build for this computer"
      );
      let mut empty = here;
      empty.size = 0;
      assert_eq!(
         fits_here(&empty).unwrap_err(),
         "Discord package URL or size is invalid"
      );
   }
}
