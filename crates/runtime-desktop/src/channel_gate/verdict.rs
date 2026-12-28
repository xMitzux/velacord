use phoenix_runtime::update::Channel;

use crate::discord_pins::{
   Pin,
   Pins,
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
   pub fn update_first(self, version: &str) -> String {
      if self == Self::Unmanaged {
         return format!(
            "Prerelease needs Discord {version}, and Velacord can only update a Discord that \
             install-discord.sh installed. Update this one to {version} first, or install it \
             with `curl -fsSL https://assets.velacord.dev/plugins/install-discord.sh | sh -s -- \
             --channel prerelease`."
         );
      }
      format!(
         "Prerelease needs Discord {version}. Update Discord to {version} or newer first \
          (Discord's own updater does), then turn this on again."
      )
   }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
   Switch,
   SwitchUntested { pin: String },
   SwitchStaged { pin: String },
   Download(Pin),
   Refuse(String),
}

pub fn decide(
   target: Channel,
   installed: Option<&str>,
   pins: Result<&Pins, &str>,
   updater: Updater,
   is_staged: impl Fn(&str) -> bool,
) -> Verdict {
   let installed = installed.and_then(parts);
   match target {
      Channel::Stable => to_stable(installed.as_deref(), pins.ok()),
      Channel::Prerelease => {
         let verdict = to_prerelease(installed.as_deref(), pins, updater, is_staged);
         verdict.unwrap_or_else(Verdict::Refuse)
      },
   }
}

fn to_stable(installed: Option<&[u32]>, pins: Option<&Pins>) -> Verdict {
   let pin = pins.and_then(|pins| pins.pin.as_ref());
   let older = pin.filter(|pin| {
      let versions = installed.zip(parts(&pin.version));
      versions.is_some_and(|(installed, tested)| *installed > *tested)
   });
   older.map_or(Verdict::Switch, |pin| {
      Verdict::SwitchUntested {
         pin: pin.version.clone(),
      }
   })
}

fn to_prerelease(
   installed: Option<&[u32]>,
   pins: Result<&Pins, &str>,
   updater: Updater,
   is_staged: impl Fn(&str) -> bool,
) -> Result<Verdict, String> {
   let label = Channel::Prerelease.label();
   let pins = pins.map_err(|err| {
      format!(
         "Couldn't check which Discord build {label} needs ({err}). Velacord stays on Stable; try \
          again when you're online."
      )
   })?;
   let Some(pin) = &pins.pin else {
      return Ok(Verdict::Switch);
   };
   let version = &pin.version;
   let needed = parts(version)
      .ok_or_else(|| format!("{label}'s discord.json has no valid Discord version."))?;
   let installed = installed.ok_or_else(|| {
      format!(
         "Velacord can't read which Discord build is installed, so it can't check it against \
          Discord {version}, which {label} needs."
      )
   })?;
   match updater {
      _ if *installed >= *needed => Ok(Verdict::Switch),
      Updater::Velacord if is_staged(version) => {
         Ok(Verdict::SwitchStaged {
            pin: version.clone(),
         })
      },
      Updater::Velacord => Ok(Verdict::Download(pin.clone())),
      Updater::Unmanaged | Updater::Discord => Err(updater.update_first(version)),
   }
}

#[cfg(test)]
pub mod tests {
   use super::*;

   const OLD: &str = "0.1.0.2498";
   const NEW: &str = "2.0.100825";
   const NEWER: &str = "2.0.100900";

   pub fn pins(version: &str) -> Pins {
      let pin = Pin {
         version:  version.into(),
         url:      "https://example.org".into(),
         sha256:   "0".into(),
         size:     230 << 20,
         previous: None,
      };
      Pins {
         pin:       Some(pin),
         supported: None,
      }
   }

   fn prerelease(installed: Option<&str>, pins: Result<&Pins, &str>, updater: Updater) -> Verdict {
      decide(Channel::Prerelease, installed, pins, updater, |_| false)
   }

   #[test]
   fn an_older_discord_is_downloaded_first() {
      let pins = pins(NEW);
      let on = |installed| prerelease(Some(installed), Ok(&pins), Updater::Velacord);
      assert_eq!(on(OLD), Verdict::Download(pins.pin.clone().unwrap()));
      assert_eq!([NEW, NEWER].map(on), [Verdict::Switch, Verdict::Switch]);
      let staged = decide(
         Channel::Prerelease,
         Some(OLD),
         Ok(&pins),
         Updater::Velacord,
         |version| version == NEW,
      );
      assert_eq!(staged, Verdict::SwitchStaged { pin: NEW.into() });
   }

   #[test]
   fn what_cant_be_checked_or_downloaded_is_refused() {
      let pins = pins(NEW);
      let why = |installed, pins, updater| {
         match prerelease(installed, pins, updater) {
            Verdict::Refuse(why) => why,
            other => panic!("{other:?}"),
         }
      };
      let old = Some(OLD);
      assert!(why(old, Err("HTTP 404"), Updater::Velacord).contains("(HTTP 404)"));
      let by_discord = why(old, Ok(&pins), Updater::Discord);
      assert!(by_discord.contains("Update Discord to 2.0.100825 or newer first"));
      let by_hand = why(old, Ok(&pins), Updater::Unmanaged);
      assert!(by_hand.contains(
         "`curl -fsSL https://assets.velacord.dev/plugins/install-discord.sh | sh -s -- --channel \
          prerelease`"
      ));
      assert!(why(None, Ok(&pins), Updater::Velacord).contains("can't read which"));
      assert!(why(old, Ok(&self::pins("2.0.x")), Updater::Velacord).contains("no valid"));
   }

   #[test]
   fn a_new_enough_discord_needs_nobody() {
      let pins = pins(NEW);
      for updater in [Updater::Discord, Updater::Unmanaged] {
         assert_eq!(prerelease(Some(NEW), Ok(&pins), updater), Verdict::Switch);
      }
      let none = Pins::default();
      assert_eq!(
         prerelease(Some(OLD), Ok(&none), Updater::Velacord),
         Verdict::Switch
      );
   }

   #[test]
   fn stable_is_always_possible() {
      let pins = pins(OLD);
      let on = |installed, pins| {
         decide(Channel::Stable, installed, pins, Updater::Velacord, |_| {
            false
         })
      };
      assert_eq!(on(Some(NEW), Ok(&pins)), Verdict::SwitchUntested {
         pin: OLD.into(),
      });
      for installed in [Some(OLD), Some("0.1.0.2383"), Some("2.0.x"), None] {
         assert_eq!(on(installed, Ok(&pins)), Verdict::Switch);
      }
      assert_eq!(on(Some(NEW), Err("offline")), Verdict::Switch);
      assert_eq!(on(Some(NEW), Ok(&self::pins("2.0.x"))), Verdict::Switch);
   }
}
