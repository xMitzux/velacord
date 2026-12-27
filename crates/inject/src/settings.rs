use std::{
   fs,
   io,
   path::{
      Path,
      PathBuf,
   },
};

use crate::{
   discord,
   trouble::{
      Explain as _,
      Result,
   },
};

pub const DATA_FOLDER: &str = "VelacordData";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channel {
   Stable,
   Prerelease,
}

impl Channel {
   pub fn named(name: &str) -> Option<Self> {
      [Self::Stable, Self::Prerelease]
         .into_iter()
         .find(|channel| channel.name() == name.trim())
   }

   pub fn that_built(version: &str) -> Self {
      if version.contains("-pre.") {
         Self::Prerelease
      } else {
         Self::Stable
      }
   }

   pub fn on(self, site: &str) -> String {
      match self {
         Self::Stable => site.to_owned(),
         Self::Prerelease => format!("{site}/prerelease"),
      }
   }

   const fn name(self) -> &'static str {
      match self {
         Self::Stable => "stable",
         Self::Prerelease => "prerelease",
      }
   }
}

pub struct Settings {
   file: PathBuf,
   text: io::Result<String>,
}

impl Settings {
   pub fn read(local: &Path, app: &Path) -> Self {
      let own = local.join(DATA_FOLDER);
      let folder = if own.is_dir() {
         own
      } else {
         discord::data_dir(local, app).join("velacord")
      };
      let file = folder.join("launcher.conf");
      let text = match fs::read_to_string(&file) {
         Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(String::new()),
         text => text,
      };
      Self { file, text }
   }

   pub fn updates(&self) -> bool {
      self.every("auto_update").all(|value| value != "false")
   }

   pub fn channel(&self) -> Channel {
      self
         .every("channel")
         .last()
         .and_then(Channel::named)
         .unwrap_or(Channel::Stable)
   }

   pub fn switch_to(&self, channel: Channel) -> Result<()> {
      let text = self
         .text
         .as_deref()
         .map_err(|err| format!("Velacord couldn't read {}: {err}", self.file.display()))?;
      if self.channel() == channel {
         return Ok(());
      }
      let mut lines = text
         .lines()
         .filter(|line| setting(line).is_none_or(|(name, _)| name != "channel"))
         .map(str::to_owned)
         .collect::<Vec<_>>();
      lines.push(format!("channel={}\n", channel.name()));
      save(&self.file, &lines.join("\n")).explain(|| {
         format!(
            "Velacord couldn't save its channel in {}.",
            self.file.display()
         )
      })
   }

   fn every<'a>(&'a self, wanted: &'a str) -> impl Iterator<Item = &'a str> {
      let text = self.text.as_deref().unwrap_or_default();
      text
         .lines()
         .filter_map(setting)
         .filter(move |(name, _)| *name == wanted)
         .map(|(_, value)| value)
   }
}

fn setting(line: &str) -> Option<(&str, &str)> {
   let (name, value) = line.split_once('=')?;
   Some((name.trim(), value.trim()))
}

fn save(file: &Path, text: &str) -> io::Result<()> {
   if let Some(folder) = file.parent() {
      fs::create_dir_all(folder)?;
   }
   let fresh = file.with_extension("conf.launcher");
   fs::write(&fresh, text)?;
   fs::rename(fresh, file)
}

#[cfg(test)]
mod tests {
   use super::*;
   use crate::scratch::Folder;

   fn with(text: &str) -> Settings {
      Settings {
         file: PathBuf::new(),
         text: Ok(text.to_owned()),
      }
   }

   #[test]
   fn updates_stay_on_until_somebody_turns_them_off() {
      for on in [
         "",
         "auto_update=true",
         "auto_update",
         "auto_updates=false",
         "x=auto_update=false",
      ] {
         assert!(with(on).updates(), "{on}");
      }
      for off in [
         "auto_update=false",
         "a=b\r\n auto_update = false \r\nc=d",
         "auto_update=false\nauto_update=true",
      ] {
         assert!(!with(off).updates(), "{off}");
      }
   }

   #[test]
   fn the_last_channel_counts_and_an_unknown_one_is_stable() {
      for (text, channel) in [
         ("", Channel::Stable),
         ("channel = prerelease\r\n", Channel::Prerelease),
         ("channel=prerelease\nchannel=stable", Channel::Stable),
         ("channel=prerelease\nchannel=nightly", Channel::Stable),
         ("channels=prerelease", Channel::Stable),
      ] {
         assert_eq!(with(text).channel(), channel, "{text}");
      }
      assert_eq!(
         Channel::that_built("2026.12.07.1200-abc1234-pre.3"),
         Channel::Prerelease
      );
      assert_eq!(
         Channel::that_built("2026.12.07.1200-abc1234"),
         Channel::Stable
      );
      assert_eq!(Channel::Stable.on("https://a.test"), "https://a.test");
      assert_eq!(
         Channel::Prerelease.on("https://a.test"),
         "https://a.test/prerelease"
      );
   }

   #[test]
   fn a_new_channel_is_kept_next_to_the_other_settings() {
      let local = Folder::new();
      let app = local.at(r"DiscordPhoenix\app");
      let old_place = r"DiscordPhoenix\velacord\launcher.conf";
      Settings::read(local.path(), &app)
         .switch_to(Channel::Stable)
         .unwrap();
      assert!(!local.at(old_place).exists());
      Settings::read(local.path(), &app)
         .switch_to(Channel::Prerelease)
         .unwrap();
      assert_eq!(local.read(old_place), "channel=prerelease\n");

      local.put(
         r"VelacordData\launcher.conf",
         "onboarded=true\nchannel=stable\nauto_update=false\n",
      );
      let settings = Settings::read(local.path(), &app);
      assert_eq!(settings.channel(), Channel::Stable);
      settings.switch_to(Channel::Prerelease).unwrap();
      assert_eq!(
         local.read(r"VelacordData\launcher.conf"),
         "onboarded=true\nauto_update=false\nchannel=prerelease\n"
      );
      assert_eq!(local.names("VelacordData"), ["launcher.conf"]);
   }

   #[test]
   fn settings_that_cannot_be_read_only_stop_a_change() {
      let local = Folder::new();
      let file = local.at(r"VelacordData\launcher.conf");
      fs::create_dir_all(&file).unwrap();
      let settings = Settings::read(local.path(), Path::new("app"));
      assert_eq!(settings.channel(), Channel::Stable);
      assert!(settings.updates());
      let told = settings
         .switch_to(Channel::Prerelease)
         .unwrap_err()
         .for_people();
      assert!(
         told.starts_with(&format!("Velacord couldn't read {}: ", file.display())),
         "{told}"
      );
   }
}
