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
         discord::folder_for_data(local, app).join("velacord")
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
         .map_err(|err| format!("{} can't be read: {err}", self.file.display()))?;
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
            "The channel you picked couldn't be saved in {}.",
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
      for (text, on) in [
         ("channel=stable", true),
         ("auto_update=", true),
         ("auto_update=False", true),
         ("no_auto_update=false", true),
         ("auto_update false", true),
         ("note=auto_update=false", true),
         ("auto_update=false", false),
         ("onboarded=true\r\n\tauto_update =false\r\n", false),
         ("auto_update=true\nauto_update=false", false),
         ("auto_update=false\nauto_update=yes", false),
      ] {
         assert_eq!(with(text).updates(), on, "{text:?}");
      }
   }

   #[test]
   fn the_last_channel_counts_and_an_unknown_one_is_stable() {
      let picks_prerelease = |text: &&str| with(text).channel() == Channel::Prerelease;
      let texts = [
         "auto_update=false",
         "channel=prerelease",
         "channel=stable\r\nchannel =  prerelease \r\nonboarded=true",
         "channel=prerelease\r\nchannel=stable",
         "channel=prerelease\r\nchannel=beta",
         "last_channel=prerelease",
         "channel prerelease",
      ];
      let picked = texts.iter().filter(|text| picks_prerelease(text));
      assert!(picked.eq(&texts[1..3]));
   }

   #[test]
   fn each_channel_has_its_own_builds_and_folder() {
      for (channel, built, folder) in [
         (Channel::Stable, "2099.01.31.0815-0dd1e5f00", "http://a.b/c"),
         (
            Channel::Prerelease,
            "2099.01.31.0815-0dd1e5f00-pre.77",
            "http://a.b/c/prerelease",
         ),
      ] {
         assert_eq!(Channel::that_built(built), channel);
         assert_eq!(channel.on("http://a.b/c"), folder);
      }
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
         told.starts_with(&format!("{} can't be read: ", file.display())),
         "{told}"
      );
   }
}
