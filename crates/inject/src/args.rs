use std::{
   ffi::OsString,
   iter::Peekable,
   path::{
      Path,
      PathBuf,
   },
};

use crate::{
   settings::Channel,
   trouble::Result,
};

const WITHOUT_PLUGINS: [&str; 2] = ["--no-runtime", "--gate-only"];

#[derive(Debug, PartialEq, Eq)]
pub struct Asked {
   pub wait_for: Option<u32>,
   pub channel:  Option<Channel>,
   pub discord:  Option<PathBuf>,
   pub task:     Task,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Task {
   Uninstall { settings: Option<PathBuf> },
   Start(Order),
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Order {
   pub loader:          Option<PathBuf>,
   pub without_plugins: bool,
   pub for_discord:     Vec<OsString>,
}

impl Asked {
   pub fn read(
      given: impl IntoIterator<Item = OsString>,
      channel_outside: Option<&str>,
   ) -> Result<Self> {
      let mut given = Given(given.into_iter().peekable());
      let wait_for = given
         .value(
            "--wait-pid",
            "--wait-pid comes with the number of a process",
         )?
         .map(|pid| {
            pid.to_str()
               .and_then(|pid| pid.parse().ok())
               .ok_or("--wait-pid comes with the number of a process")
         })
         .transpose()?;
      let channel = given.value(
         "--channel",
         "stable and prerelease are the values for --channel",
      )?;
      let channel = channel
         .as_ref()
         .map(|name| name.to_string_lossy())
         .or(channel_outside.map(Into::into))
         .map(|name| {
            Channel::named(&name).ok_or_else(|| {
               format!(
                  "{name:?} isn't one of Velacord's channels, those are stable and prerelease."
               )
            })
         })
         .transpose()?;
      let discord = given.value(
         "--discord",
         "--discord comes with the folder of your Discord Phoenix",
      )?;
      Ok(Self {
         wait_for,
         channel,
         discord: discord.map(PathBuf::from),
         task: given.task(),
      })
   }
}

struct Given<Words: Iterator>(Peekable<Words>);

impl<Words: Iterator<Item = OsString>> Given<Words> {
   fn word(&mut self, wanted: &str) -> bool {
      self.0.next_if(|next| next == wanted).is_some()
   }

   fn value(&mut self, name: &str, missing: &str) -> Result<Option<OsString>> {
      if !self.word(name) {
         return Ok(None);
      }
      match self.0.next() {
         Some(value) if !value.is_empty() => Ok(Some(value)),
         _ => Err(missing.into()),
      }
   }

   fn without_plugins(&mut self) -> bool {
      let mut asked = false;
      while WITHOUT_PLUGINS.iter().any(|word| self.word(word)) {
         asked = true;
      }
      asked
   }

   fn task(mut self) -> Task {
      if self.word("--uninstall") {
         let delete = self.word("--delete-settings");
         return Task::Uninstall {
            settings: self.0.next().filter(|_| delete).map(PathBuf::from),
         };
      }
      let before = self.without_plugins();
      let loader = self.0.next_if(|next| {
         Path::new(next)
            .extension()
            .is_some_and(|kind| kind.eq_ignore_ascii_case("dll"))
      });
      let after = self.without_plugins();
      self.word("--");
      Task::Start(Order {
         loader:          loader.map(PathBuf::from),
         without_plugins: before || after,
         for_discord:     self.0.collect(),
      })
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   fn read(words: &[&str], outside: Option<&str>) -> Result<Asked> {
      Asked::read(words.iter().map(OsString::from), outside)
   }

   fn start(loader: Option<&str>, without_plugins: bool, rest: &[&str]) -> Task {
      Task::Start(Order {
         loader: loader.map(PathBuf::from),
         without_plugins,
         for_discord: rest.iter().map(OsString::from).collect(),
      })
   }

   #[test]
   fn reads_what_a_shortcut_a_link_and_a_restart_pass() {
      for (words, task) in [
         (&[][..], start(None, false, &[])),
         (&["--"], start(None, false, &[])),
         (
            &["--", "--url", "--", "discord://x"],
            start(None, false, &["--url", "--", "discord://x"]),
         ),
         (
            &["--start-inactive"],
            start(None, false, &["--start-inactive"]),
         ),
         (&["--no-runtime"], start(None, true, &[])),
         (
            &["--gate-only", r"C:\a b\x.DLL", "--no-runtime", "--", "y"],
            start(Some(r"C:\a b\x.DLL"), true, &["y"]),
         ),
         (&["x.dll", "y.dll"], start(Some("x.dll"), false, &["y.dll"])),
         (&["--", "x.dll"], start(None, false, &["x.dll"])),
         (&["--uninstall"], Task::Uninstall { settings: None }),
         (&["--uninstall", "--delete-settings"], Task::Uninstall {
            settings: None,
         }),
         (&["--uninstall", "C:\\x"], Task::Uninstall {
            settings: None,
         }),
         (
            &["--uninstall", "--delete-settings", "C:\\x"],
            Task::Uninstall {
               settings: Some("C:\\x".into()),
            },
         ),
      ] {
         let asked = read(words, None).unwrap();
         assert_eq!(asked.task, task, "{words:?}");
         assert_eq!(
            (asked.wait_for, asked.channel, asked.discord),
            (None, None, None)
         );
      }
   }

   #[test]
   fn reads_the_words_in_front_in_their_order() {
      let words = [
         "--wait-pid",
         "4242",
         "--channel",
         "prerelease",
         "--discord",
         r"C:\Canary",
         "--uninstall",
      ];
      assert_eq!(read(&words, Some("stable")).unwrap(), Asked {
         wait_for: Some(4242),
         channel:  Some(Channel::Prerelease),
         discord:  Some(r"C:\Canary".into()),
         task:     Task::Uninstall { settings: None },
      });
      assert_eq!(
         read(&[], Some("prerelease")).unwrap().channel,
         Some(Channel::Prerelease)
      );
      let late = read(&["--discord", "x", "--channel", "stable"], None).unwrap();
      assert_eq!(late.task, start(None, false, &["--channel", "stable"]));
   }

   #[test]
   fn says_what_is_missing() {
      for (words, outside, told) in [
         (
            &["--wait-pid"][..],
            None,
            "--wait-pid comes with the number of a process",
         ),
         (
            &["--wait-pid", "x"],
            None,
            "--wait-pid comes with the number of a process",
         ),
         (
            &["--channel"],
            None,
            "stable and prerelease are the values for --channel",
         ),
         (
            &["--discord"],
            None,
            "--discord comes with the folder of your Discord Phoenix",
         ),
         (
            &["--discord", ""],
            None,
            "--discord comes with the folder of your Discord Phoenix",
         ),
         (
            &["--channel", "beta"],
            None,
            "\"beta\" isn't one of Velacord's channels, those are stable and prerelease.",
         ),
         (
            &[],
            Some("beta"),
            "\"beta\" isn't one of Velacord's channels, those are stable and prerelease.",
         ),
      ] {
         assert_eq!(
            read(words, outside).unwrap_err().for_people(),
            told,
            "{words:?}"
         );
      }
   }
}
