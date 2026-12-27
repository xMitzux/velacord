use std::{
   fs,
   io::ErrorKind,
   path::PathBuf,
   sync::Mutex,
};

use super::{
   VERSION,
   catalog,
   search,
};
use crate::{
   atomic_file,
   fetch::{
      self,
      FetchError,
   },
   shared::held,
};

const ASSETS: &str = "https://assets.velacord.dev/";
const OLDER_DISCORD_BUILDS: &str = "https://update.velacord.dev/discord.json";
const CONF: &str = "launcher.conf";
const KEY: &str = "channel";

static CHANNEL: Mutex<Option<Channel>> = Mutex::new(None);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Channel {
   #[default]
   Stable,
   Prerelease,
}

impl Channel {
   pub const ALL: [Self; 2] = [Self::Stable, Self::Prerelease];

   const fn names(self) -> [&'static str; 2] {
      match self {
         Self::Stable => ["stable", "Stable"],
         Self::Prerelease => ["prerelease", "Prerelease"],
      }
   }

   #[must_use]
   pub const fn name(self) -> &'static str {
      let [name, _] = self.names();
      name
   }

   #[must_use]
   pub const fn label(self) -> &'static str {
      let [_, label] = self.names();
      label
   }

   #[must_use]
   pub fn parse(name: &str) -> Option<Self> {
      let name = name.trim();
      Self::ALL.into_iter().find(|known| known.name() == name)
   }

   #[must_use]
   pub fn assets(self) -> String {
      let folder = match self {
         Self::Stable => "",
         Self::Prerelease => "prerelease/",
      };
      format!("{ASSETS}{folder}")
   }

   #[must_use]
   pub fn of_build() -> Self {
      Self::of_version(VERSION)
   }

   #[must_use]
   pub fn of_version(version: &str) -> Self {
      let is_early = version.contains("-pre.");
      Self::ALL[usize::from(is_early)]
   }

   #[must_use]
   pub fn from_conf(conf: &str) -> Self {
      let last = conf.lines().filter_map(chosen).last();
      last.and_then(Self::parse).unwrap_or_default()
   }
}

fn chosen(line: &str) -> Option<&str> {
   let (key, value) = line.split_once('=')?;
   (key.trim() == KEY).then_some(value)
}

fn with_channel(conf: &str, channel: Channel) -> String {
   let others = conf.lines().filter(|line| chosen(line).is_none());
   let choice = format!("{KEY}={}", channel.name());
   let lines = others.chain([&*choice]);
   lines.flat_map(|line| [line, "\n"]).collect()
}

#[must_use]
pub fn channel() -> Channel {
   let mut current = held(&CHANNEL);
   if let Some(channel) = *current {
      return channel;
   }
   let Some(state) = crate::state() else {
      return Channel::default();
   };
   let conf = fs::read_to_string(state.home.join(CONF)).unwrap_or_else(|error| {
      if error.kind() != ErrorKind::NotFound {
         log::warn!("{CONF}: {error}, using the stable channel");
      }
      String::new()
   });
   *current.insert(Channel::from_conf(&conf))
}

pub fn select_channel(channel: Channel) -> Result<(), String> {
   let state = crate::state().ok_or("the runtime has not started")?;
   let file = state.home.join(CONF);
   let conf = match fs::read_to_string(&file) {
      Err(error) if error.kind() == ErrorKind::NotFound => Ok(String::new()),
      read => read,
   };
   let written = conf.and_then(|conf| {
      let conf = with_channel(&conf, channel);
      atomic_file::replace(&file, conf.as_bytes())
   });
   written.map_err(|error| format!("{}: {error}", file.display()))?;
   *held(&CHANNEL) = Some(channel);
   search::forget();
   catalog::forget();
   log::info!("update channel: {}", channel.name());
   crate::refresh_settings();
   Ok(())
}

pub fn discord_builds_of(channel: Channel) -> Result<Vec<u8>, FetchError> {
   discord_builds(channel, fetch::get)
}

fn discord_builds(
   channel: Channel,
   get: impl Fn(&str) -> Result<Vec<u8>, FetchError>,
) -> Result<Vec<u8>, FetchError> {
   let builds = get(&format!("{}discord.json", channel.assets()));
   let is_missing = matches!(builds, Err(FetchError::Status { status: 404, .. }));
   if is_missing && channel == Channel::Stable {
      return get(OLDER_DISCORD_BUILDS);
   }
   builds
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum LoaderUpdates {
   InApp,
   #[default]
   ByHand,
   Development(Option<PathBuf>),
}

impl LoaderUpdates {
   pub(super) fn here() -> Self {
      let platform = crate::platform();
      platform
         .map(crate::Platform::loader_updates)
         .unwrap_or_default()
   }

   pub(super) const fn are_off(&self) -> bool {
      matches!(self, Self::Development(_))
   }

   #[must_use]
   pub fn development_note(&self) -> Option<String> {
      let Self::Development(file) = self else {
         return None;
      };
      let file = file.as_ref().map(|file| format!(" ({})", file.display()));
      let file = file.unwrap_or_default();
      Some(format!("Development build{file}: loader updates are off"))
   }
}

#[cfg(test)]
mod tests {
   use std::cell::RefCell;

   use super::*;

   const BOTH: [Channel; 2] = Channel::ALL;

   #[test]
   fn the_last_choice_in_the_file_counts() {
      let cases = [
         ("", Channel::Stable),
         (
            "onboarded=true\nchannel = prerelease\r\n",
            Channel::Prerelease,
         ),
         ("channel=prerelease\nchannel=beta\n", Channel::Stable),
         ("channel=beta\nchannel=prerelease", Channel::Prerelease),
         ("channels=prerelease\nchannel", Channel::Stable),
      ];
      for (conf, channel) in cases {
         assert_eq!(Channel::from_conf(conf), channel, "{conf:?}");
      }
   }

   #[test]
   fn choosing_a_channel_keeps_the_other_lines() {
      let conf = "onboarded=true\nchannel=stable\n channel =x\nauto_update=false";
      let conf = with_channel(conf, Channel::Prerelease);
      assert_eq!(
         conf,
         "onboarded=true\nauto_update=false\nchannel=prerelease\n"
      );
      for channel in BOTH {
         assert_eq!(Channel::from_conf(&with_channel(&conf, channel)), channel);
         assert_eq!(Channel::parse(channel.name()), Some(channel));
      }
   }

   #[test]
   fn versions_tell_their_channel() {
      let early = "2026.12.07.1200-abc1234-pre.42";
      assert_eq!(Channel::of_version(early), Channel::Prerelease);
      for version in ["2026.12.07.1200-abc1234", "0", ""] {
         assert_eq!(Channel::of_version(version), Channel::Stable);
      }
   }

   #[test]
   fn only_the_stable_list_of_discord_builds_has_an_older_address() {
      let ask = |channel, status| {
         let asked = RefCell::new(Vec::new());
         let builds = discord_builds(channel, |url| {
            asked.borrow_mut().push(url.to_owned());
            let is_there = status == 200 || url == OLDER_DISCORD_BUILDS;
            is_there.then(|| url.into()).ok_or(FetchError::Status {
               url: url.to_owned(),
               status,
            })
         });
         (builds.is_ok(), asked.into_inner())
      };
      let addresses = [
         "https://assets.velacord.dev/discord.json".to_owned(),
         "https://assets.velacord.dev/prerelease/discord.json".to_owned(),
      ];
      for (channel, address) in BOTH.into_iter().zip(&addresses) {
         assert_eq!(ask(channel, 200), (true, vec![address.clone()]));
         assert_eq!(ask(channel, 503), (false, vec![address.clone()]));
      }
      let [stable, early] = addresses;
      let older = OLDER_DISCORD_BUILDS.to_owned();
      assert_eq!(ask(Channel::Stable, 404), (true, vec![stable, older]));
      assert_eq!(ask(Channel::Prerelease, 404), (false, vec![early]));
   }

   #[test]
   fn a_development_build_says_so() {
      let note = |updates: LoaderUpdates| updates.development_note();
      assert_eq!(note(LoaderUpdates::InApp), None);
      assert_eq!(note(LoaderUpdates::ByHand), None);
      let unnamed = note(LoaderUpdates::Development(None)).unwrap();
      assert_eq!(unnamed, "Development build: loader updates are off");
      let named = note(LoaderUpdates::Development(Some("/src/lib.so".into()))).unwrap();
      assert_eq!(
         named,
         "Development build (/src/lib.so): loader updates are off"
      );
   }
}
