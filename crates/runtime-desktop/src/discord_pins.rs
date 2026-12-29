use std::{
   collections::HashMap,
   env::{
      self,
      consts::{
         ARCH,
         OS,
      },
   },
   fs,
   sync::Mutex,
};

use phoenix_runtime::{
   fetch::get,
   update::{
      self,
      Channel,
   },
};
use serde::Deserialize;

use crate::switches::locked;

pub const VELACORD: &str = env!("CARGO_PKG_VERSION");
const OWN_LIST: &str = "VELACORD_DISCORD_BUILDS";
const CHANNEL_SLOT: &str = "{channel}";
const THIS_COMPUTER: [&str; 2] = ["http://127.0.0.1:", "http://localhost:"];

static LAST: Mutex<Option<BuildList>> = Mutex::new(None);

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct PinnedBuild {
   #[serde(default)]
   pub previous: Option<OlderBuild>,
   pub size:     u64,
   pub sha256:   String,
   pub url:      String,
   pub version:  String,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct OlderBuild {
   pub version: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BuildList {
   pub pin:       Option<PinnedBuild>,
   pub supported: Option<String>,
}

#[expect(
   clippy::cast_precision_loss,
   reason = "sizes of downloads, shown rounded"
)]
pub const fn mb(bytes: u64) -> f64 {
   bytes as f64 / (1 << 20) as f64
}

pub fn parts(version: &str) -> Option<Vec<u32>> {
   let numbers = version.split('.').map(str::parse);
   numbers.collect::<Result<_, _>>().ok()
}

impl PinnedBuild {
   pub const fn mb(&self) -> f64 {
      mb(self.size)
   }
}

impl BuildList {
   fn parse(list: &[u8]) -> Result<Self, String> {
      #[derive(Deserialize)]
      struct List {
         #[serde(default)]
         desktop: HashMap<String, String>,
         #[serde(default)]
         distros: HashMap<String, PinnedBuild>,
      }

      let mut list: List =
         serde_json::from_slice(list).map_err(|err| format!("discord.json: {err}"))?;
      Ok(Self {
         pin:       list.distros.remove(&format!("{OS}-{ARCH}")),
         supported: list.desktop.remove(OS),
      })
   }

   pub fn tested(&self) -> Vec<&str> {
      let pin = self.pin.as_ref();
      let previous = pin.and_then(|pin| pin.previous.as_ref());
      let all = [
         pin.map(|pin| &pin.version),
         previous.map(|previous| &previous.version),
         self.supported.as_ref(),
      ];
      let mut tested: Vec<&str> = Vec::new();
      for version in all.into_iter().flatten() {
         if !tested.contains(&version.as_str()) {
            tested.push(version);
         }
      }
      tested
   }

   pub fn is_tested(&self, installed: &str) -> bool {
      parts(installed).is_some_and(|installed| {
         let tested = self.tested();
         tested
            .into_iter()
            .filter_map(parts)
            .any(|one| one == installed)
      })
   }

   pub fn summary(&self, installed: Option<&str>) -> String {
      let tested = self.tested().join(" and ");
      match installed {
         None if tested.is_empty() => String::new(),
         None => format!("Velacord {VELACORD} is tested with Discord {tested}."),
         Some(installed) if tested.is_empty() => format!("Discord {installed} is installed."),
         Some(installed) if self.is_tested(installed) => {
            format!("Discord {installed} is installed, a build Velacord {VELACORD} is tested with.")
         },
         Some(installed) => {
            let kept = update::kept_loader().map_or_else(String::new, |kept| {
               format!(" Velacord runs its {} loader on it.", kept.release)
            });
            format!(
               "Discord {installed} is installed. Velacord {VELACORD} is tested with {tested}, so \
                some features may be off.{kept}"
            )
         },
      }
   }
}

pub fn last() -> Option<BuildList> {
   locked(&LAST).clone()
}

pub fn fetch() -> Result<BuildList, String> {
   let pins = fetch_for(update::channel())?;
   *locked(&LAST) = Some(pins.clone());
   Ok(pins)
}

pub fn fetch_for(channel: Channel) -> Result<BuildList, String> {
   let own = own_list().filter(|list| origin_of(list).is_some());
   let list = own.map_or_else(
      || update::discord_builds_of(channel),
      |list| get(&list.replace(CHANNEL_SLOT, channel.name())),
   );
   BuildList::parse(&list.map_err(|err| err.to_string())?)
}

fn own_list() -> Option<String> {
   env::var(OWN_LIST).ok()
}

#[cfg(any(windows, target_os = "linux"))]
pub fn local_origin() -> Option<String> {
   own_list().as_deref().and_then(origin_of).map(str::to_owned)
}

fn origin_of(url: &str) -> Option<&str> {
   THIS_COMPUTER.iter().find_map(|host| {
      let port = url.strip_prefix(host)?.split('/').next()?;
      let number = !port.is_empty() && port.bytes().all(|byte| byte.is_ascii_digit());
      number.then(|| &url[..host.len() + port.len()])
   })
}

pub fn once_per_pin(record: &str, version: &str) -> bool {
   let Some(state) = phoenix_runtime::state() else {
      return false;
   };
   let record = state.home.join(record);
   let before = fs::read_to_string(&record).unwrap_or_default();
   if !is_newer(version, before.trim()) {
      return false;
   }
   let kept = fs::write(&record, version);
   if let Err(err) = &kept {
      log::warn!("discord pins: {}: {err}", record.display());
   }
   kept.is_ok()
}

fn is_newer(version: &str, before: &str) -> bool {
   parts(version).is_some_and(|version| parts(before).is_none_or(|before| version > before))
}

#[cfg(test)]
mod tests {
   use super::*;

   const NEW: &str = "2.0.100825";
   const OLD: &str = "0.1.0.2498";

   fn pins(previous: Option<&str>) -> BuildList {
      let previous =
         previous.map(|version| format!(r#", "previous": {{ "version": "{version}" }}"#));
      let previous = previous.unwrap_or_default();
      let list = format!(
         r#"{{
            "desktop": {{ "{OS}": "{NEW}", "elsewhere": "3" }},
            "distros": {{
               "{OS}-{ARCH}": {{ "version": "{NEW}", "url": "u", "sha256": "s", "size": 9{previous} }},
               "{OS}-elsewhere": {{ "version": "1", "url": "v", "sha256": "t", "size": 1 }}
            }},
            "loaders": {{}}
         }}"#
      );
      BuildList::parse(list.as_bytes()).unwrap()
   }

   #[test]
   fn the_list_holds_a_build_for_this_computer() {
      let pins = pins(Some(OLD));
      let pin = pins.pin.as_ref().unwrap();
      assert_eq!(
         (pin.url.as_str(), pin.sha256.as_str(), pin.size),
         ("u", "s", 9)
      );
      assert_eq!(pins.tested(), [NEW, OLD]);
      assert_eq!(self::pins(None).tested(), [NEW]);
      assert_eq!(BuildList::parse(b"{}").unwrap(), BuildList::default());
      assert!(
         BuildList::parse(b"[")
            .unwrap_err()
            .starts_with("discord.json: ")
      );
   }

   #[test]
   fn the_names_in_the_list_are_the_ones_the_release_writes() {
      let known = ["windows", "macos", "linux"]
         .map(|os| ["x86_64", "aarch64"].map(|arch| format!("{os}-{arch}")));
      assert!(known.concat().contains(&format!("{OS}-{ARCH}")));
   }

   #[test]
   fn only_the_named_builds_count_as_tested() {
      let both = pins(Some(OLD));
      assert!(both.is_tested(NEW) && both.is_tested(OLD));
      for other in ["0.1.0.2383", "2.0.100900", "unknown", ""] {
         assert!(!both.is_tested(other), "{other}");
      }
      assert!(!pins(None).is_tested(OLD));
      assert!(!BuildList::default().is_tested(NEW));
   }

   #[test]
   fn the_summary_says_what_is_installed_and_what_is_tested() {
      let pins = pins(Some(OLD));
      let tested = format!("Velacord {VELACORD} is tested with");
      assert_eq!(
         pins.summary(Some(OLD)),
         format!("Discord {OLD} is installed, a build {tested}.")
      );
      assert_eq!(
         pins.summary(Some("0.1.0.2383")),
         format!(
            "Discord 0.1.0.2383 is installed. {tested} {NEW} and {OLD}, so some features may be \
             off."
         )
      );
      assert_eq!(
         pins.summary(None),
         format!("{tested} Discord {NEW} and {OLD}.")
      );
      let nothing = BuildList::default();
      assert_eq!(nothing.summary(None), "");
      assert_eq!(
         nothing.summary(Some(OLD)),
         format!("Discord {OLD} is installed.")
      );
   }

   #[test]
   fn a_build_is_offered_once() {
      assert!(is_newer(NEW, "") && is_newer(NEW, "garbage"));
      assert!(is_newer(NEW, OLD) && is_newer("2.0.100900", NEW));
      assert!(!is_newer(NEW, NEW) && !is_newer(OLD, NEW));
      assert!(!is_newer("2.0.x", ""));
   }

   #[test]
   fn an_own_list_comes_from_this_computer_only() {
      for (url, origin) in [
         (
            "http://127.0.0.1:8123/discord.json",
            Some("http://127.0.0.1:8123"),
         ),
         (
            "http://127.0.0.1:8123/{channel}.json",
            Some("http://127.0.0.1:8123"),
         ),
         ("http://localhost:80", Some("http://localhost:80")),
         ("http://127.0.0.1.evil.com/discord.json", None),
         ("http://127.0.0.1:80@evil.com/discord.json", None),
         ("http://127.0.0.1:/discord.json", None),
         ("https://example.com:443/discord.json", None),
      ] {
         assert_eq!(origin_of(url), origin, "{url}");
      }
   }

   #[test]
   fn sizes_are_shown_in_megabytes() {
      assert!((mb(3 << 19) - 1.5).abs() < 1.0e-9);
   }
}
