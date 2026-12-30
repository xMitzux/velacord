use phoenix_runtime::update::Channel;

use crate::tested_builds::{
   BuildList,
   PinnedBuild,
   parts,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(
   target_os = "macos",
   expect(dead_code, reason = "on a Mac only Discord updates Discord")
)]
pub enum Updater {
   Velacord,
   Unmanaged,
   #[cfg_attr(
      target_os = "linux",
      expect(dead_code, reason = "Discord has no updater of its own on Linux")
   )]
   Discord,
}

impl Updater {
   pub fn words_for_update(self, version: &str) -> String {
      if self == Self::Unmanaged {
         return format!(
            "Prerelease runs on Discord {version}. Velacord can only swap Discord builds when install-discord.sh put them there. Bring this one to {version} yourself, or set Discord up with `curl -fsSL https://assets.velacord.dev/plugins/install-discord.sh | sh -s -- --channel prerelease`."
         );
      }
      format!(
         "Prerelease runs on Discord {version}. Let Discord update itself to {version} or later, \
          then flip this switch again."
      )
   }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
   Switch,
   AskSwitch { pin: String },
   SwitchReady { pin: String },
   Download(PinnedBuild),
   Reject(String),
}

pub fn judge(
   target: Channel,
   installed: Option<&str>,
   pins: Result<&BuildList, &str>,
   updater: Updater,
   lies_ready: impl Fn(&str) -> bool,
) -> Verdict {
   let installed = installed.and_then(parts);
   if target == Channel::Stable {
      return to_stable(installed.as_deref(), pins.ok());
   }
   verdict_on_prerelease(installed.as_deref(), pins, updater, lies_ready)
      .unwrap_or_else(Verdict::Reject)
}

fn to_stable(installed: Option<&[u32]>, pins: Option<&BuildList>) -> Verdict {
   let pin = pins.and_then(|pins| pins.pin.as_ref());
   let older = pin.filter(|pin| {
      let versions = installed.zip(parts(&pin.version));
      versions.is_some_and(|(installed, tested)| *installed > *tested)
   });
   older.map_or(Verdict::Switch, |pin| {
      Verdict::AskSwitch {
         pin: pin.version.clone(),
      }
   })
}

fn verdict_on_prerelease(
   installed: Option<&[u32]>,
   pins: Result<&BuildList, &str>,
   updater: Updater,
   lies_ready: impl Fn(&str) -> bool,
) -> Result<Verdict, String> {
   let label = Channel::Prerelease.label();
   let pins = pins.map_err(|err| {
      format!(
         "The Discord build for {label} is unknown right now ({err}). You stay on Stable; try \
          once more when you have internet."
      )
   })?;
   let Some(pin) = &pins.pin else {
      return Ok(Verdict::Switch);
   };
   let version = &pin.version;
   let needed = parts(version)
      .ok_or_else(|| format!("The discord.json of {label} names no usable Discord version."))?;
   let installed = installed.ok_or_else(|| {
      format!(
         "The installed Discord build can't be recognized, so there's nothing to compare with \
          Discord {version}, the one {label} runs on."
      )
   })?;
   match updater {
      _ if *installed >= *needed => Ok(Verdict::Switch),
      Updater::Velacord if lies_ready(version) => {
         Ok(Verdict::SwitchReady {
            pin: version.clone(),
         })
      },
      Updater::Velacord => Ok(Verdict::Download(pin.clone())),
      Updater::Unmanaged | Updater::Discord => Err(updater.words_for_update(version)),
   }
}

#[cfg(test)]
pub mod tests {
   use super::*;

   const OLD: &str = "0.1.0.2498";
   const NEW: &str = "2.0.100825";
   const NEWER: &str = "2.0.100900";

   pub fn pins(version: &str) -> BuildList {
      let pin = format!(r#"{{"version":"{version}","url":"u","sha256":"5e","size":241172480}}"#);
      BuildList {
         pin:       serde_json::from_str(&pin).unwrap(),
         supported: None,
      }
   }

   fn prerelease(
      installed: Option<&str>,
      pins: Result<&BuildList, &str>,
      updater: Updater,
   ) -> Verdict {
      judge(Channel::Prerelease, installed, pins, updater, |_| false)
   }

   #[test]
   fn an_older_discord_is_downloaded_first() {
      let pins = pins(NEW);
      let on = |installed| prerelease(Some(installed), Ok(&pins), Updater::Velacord);
      assert_eq!(on(OLD), Verdict::Download(pins.pin.clone().unwrap()));
      assert_eq!([NEW, NEWER].map(on), [Verdict::Switch, Verdict::Switch]);
      let staged = judge(
         Channel::Prerelease,
         Some(OLD),
         Ok(&pins),
         Updater::Velacord,
         |version| version == NEW,
      );
      assert_eq!(staged, Verdict::SwitchReady { pin: NEW.into() });
   }

   #[test]
   fn what_cant_be_checked_or_downloaded_is_refused() {
      let pins = pins(NEW);
      let why = |installed, pins, updater| {
         match prerelease(installed, pins, updater) {
            Verdict::Reject(why) => why,
            other => panic!("{other:?}"),
         }
      };
      let old = Some(OLD);
      assert!(why(old, Err("HTTP 404"), Updater::Velacord).contains("(HTTP 404)"));
      let by_discord = why(old, Ok(&pins), Updater::Discord);
      assert!(by_discord.contains("Let Discord update itself to 2.0.100825 or later"));
      let by_hand = why(old, Ok(&pins), Updater::Unmanaged);
      assert!(by_hand.contains(
         "`curl -fsSL https://assets.velacord.dev/plugins/install-discord.sh | sh -s -- --channel \
          prerelease`"
      ));
      assert!(why(None, Ok(&pins), Updater::Velacord).contains("can't be recognized"));
      assert!(why(old, Ok(&self::pins("2.0.x")), Updater::Velacord).contains("no usable"));
   }

   #[test]
   fn a_new_enough_discord_needs_nobody() {
      let pins = pins(NEW);
      for updater in [Updater::Discord, Updater::Unmanaged] {
         assert_eq!(prerelease(Some(NEW), Ok(&pins), updater), Verdict::Switch);
      }
      let none = BuildList::default();
      assert_eq!(
         prerelease(Some(OLD), Ok(&none), Updater::Velacord),
         Verdict::Switch
      );
   }

   #[test]
   fn stable_is_always_possible() {
      let pins = pins(OLD);
      let on = |installed, pins| {
         judge(Channel::Stable, installed, pins, Updater::Velacord, |_| {
            false
         })
      };
      assert_eq!(on(Some(NEW), Ok(&pins)), Verdict::AskSwitch {
         pin: OLD.into(),
      });
      for installed in [Some(OLD), Some("0.1.0.2383"), Some("2.0.x"), None] {
         assert_eq!(on(installed, Ok(&pins)), Verdict::Switch);
      }
      assert_eq!(on(Some(NEW), Err("offline")), Verdict::Switch);
      assert_eq!(on(Some(NEW), Ok(&self::pins("2.0.x"))), Verdict::Switch);
   }
}
