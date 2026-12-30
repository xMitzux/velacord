use std::{
   fs,
   path::{
      Path,
      PathBuf,
   },
   sync::Mutex,
};

use super::{
   VERSION,
   catalog,
   search,
};
use crate::{
   fetch::{
      self,
      FetchTrouble,
   },
   shared::held,
   whole_file::{
      self,
      if_present,
   },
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
   pub fn belonging_to_build() -> Self {
      Self::belonging_to_version(VERSION)
   }

   #[must_use]
   pub fn belonging_to_version(version: &str) -> Self {
      let is_early = version.contains("-pre.");
      Self::ALL[usize::from(is_early)]
   }

   #[must_use]
   pub fn out_of_conf(conf: &str) -> Self {
      let last = conf.lines().filter_map(chosen).last();
      last.and_then(Self::parse).unwrap_or_default()
   }
}

fn chosen(line: &str) -> Option<&str> {
   let (key, value) = line.split_once('=')?;
   (key.trim() == KEY).then_some(value)
}

fn set_to_channel(conf: &str, channel: Channel) -> String {
   let others = conf.lines().filter(|line| chosen(line).is_none());
   let choice = format!("{KEY}={}", channel.name());
   let lines = others.chain([&*choice]);
   lines.flat_map(|line| [line, "\n"]).collect()
}

#[must_use]
pub fn channel() -> Channel {
   let mut current = held(&CHANNEL);
   if current.is_none() {
      *current = crate::state().map(|state| saved_channel(&state.home));
   }
   current.unwrap_or_default()
}

fn saved_channel(home: &Path) -> Channel {
   let conf = if_present(fs::read_to_string(home.join(CONF))).unwrap_or_else(|error| {
      log::warn!("{CONF} can't be read: {error}, so it's the stable channel");
      None
   });
   Channel::out_of_conf(&conf.unwrap_or_default())
}

pub fn choose_channel(channel: Channel) -> Result<(), String> {
   let state = crate::state().ok_or("Velacord's core isn't running yet")?;
   let file = state.home.join(CONF);
   let written = if_present(fs::read_to_string(&file)).and_then(|conf| {
      let conf = set_to_channel(&conf.unwrap_or_default(), channel);
      whole_file::replace(&file, conf.as_bytes())
   });
   written.map_err(|error| format!("{}: {error}", file.display()))?;
   *held(&CHANNEL) = Some(channel);
   search::forget();
   catalog::forget();
   log::info!("updates come from the channel {}", channel.name());
   crate::redraw_settings();
   Ok(())
}

pub fn builds_listed_in(channel: Channel) -> Result<Vec<u8>, FetchTrouble> {
   builds_of_discord(channel, fetch::get)
}

fn builds_of_discord(
   channel: Channel,
   get: impl Fn(&str) -> Result<Vec<u8>, FetchTrouble>,
) -> Result<Vec<u8>, FetchTrouble> {
   let builds = get(&format!("{}discord.json", channel.assets()));
   let is_missing = matches!(builds, Err(FetchTrouble::Status { status: 404, .. }));
   if is_missing && channel == Channel::Stable {
      return get(OLDER_DISCORD_BUILDS);
   }
   builds
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum CoreUpdates {
   InsideDiscord,
   #[default]
   ByHand,
   Development(Option<PathBuf>),
}

impl CoreUpdates {
   pub(super) fn here() -> Self {
      let platform = crate::platform();
      platform
         .map(crate::Platform::core_updates)
         .unwrap_or_default()
   }

   pub(super) const fn are_off(&self) -> bool {
      matches!(self, Self::Development(_))
   }

   #[must_use]
   pub fn note_for_developers(&self) -> Option<String> {
      let build = match self {
         Self::Development(None) => "Development build".to_owned(),
         Self::Development(Some(file)) => format!("Development build ({})", file.display()),
         _ => return None,
      };
      Some(build + ", so Velacord itself isn't updated")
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
         assert_eq!(Channel::out_of_conf(conf), channel, "{conf:?}");
      }
   }

   #[test]
   fn choosing_a_channel_keeps_the_other_lines() {
      let conf = "onboarded=true\nchannel=stable\n channel =x\nauto_update=false";
      let conf = set_to_channel(conf, Channel::Prerelease);
      assert_eq!(
         conf,
         "onboarded=true\nauto_update=false\nchannel=prerelease\n"
      );
      for channel in BOTH {
         assert_eq!(
            Channel::out_of_conf(&set_to_channel(&conf, channel)),
            channel
         );
         assert_eq!(Channel::parse(channel.name()), Some(channel));
      }
   }

   #[test]
   fn versions_tell_their_channel() {
      let early = "2026.12.07.1200-abc1234-pre.42";
      assert_eq!(Channel::belonging_to_version(early), Channel::Prerelease);
      for version in ["2026.12.07.1200-abc1234", "0", ""] {
         assert_eq!(Channel::belonging_to_version(version), Channel::Stable);
      }
   }

   #[test]
   fn only_the_stable_list_of_discord_builds_has_an_older_address() {
      let ask = |channel, status| {
         let asked = RefCell::new(Vec::new());
         let builds = builds_of_discord(channel, |url| {
            asked.borrow_mut().push(url.to_owned());
            let is_there = status == 200 || url == OLDER_DISCORD_BUILDS;
            is_there.then(|| url.into()).ok_or(FetchTrouble::Status {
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
      let note = |updates: CoreUpdates| updates.note_for_developers();
      assert_eq!(note(CoreUpdates::InsideDiscord), None);
      assert_eq!(note(CoreUpdates::ByHand), None);
      let unnamed = note(CoreUpdates::Development(None)).unwrap();
      assert_eq!(
         unnamed,
         "Development build, so Velacord itself isn't updated"
      );
      let named = note(CoreUpdates::Development(Some("/src/lib.so".into()))).unwrap();
      assert_eq!(
         named,
         "Development build (/src/lib.so), so Velacord itself isn't updated"
      );
   }
}
