use std::time::Duration;

use phoenix_runtime::update::{
   self,
   Channel,
};

use super::{
   Gate,
   Turn,
   Updater,
   builds,
   not_saved,
};
use crate::{
   config,
   discord_pins::{
      self,
      BuildList,
      PinnedBuild,
      parts,
   },
   discord_version,
   health,
   notices::{
      self,
      Notice,
      NoticeButton,
   },
   settings,
};

#[derive(Clone, Debug, PartialEq, Eq)]
enum Startup {
   Current,
   Older(PinnedBuild),
   Untested {
      installed: String,
      pin:       String,
   },
}

impl Startup {
   fn of(installed: Option<&str>, pins: &BuildList) -> Self {
      let known = pins.pin.as_ref().zip(installed);
      let known = known.and_then(|(pin, installed)| Some((pin, installed, parts(&pin.version)?)));
      let Some((pin, installed, needed)) = known else {
         return Self::Current;
      };
      match parts(installed) {
         Some(parts) if parts == needed => Self::Current,
         Some(parts) if parts < needed => Self::Older(pin.clone()),
         _ => {
            Self::Untested {
               installed: installed.into(),
               pin:       pin.version.clone(),
            }
         },
      }
   }
}

pub fn on_prerelease() -> bool {
   [Channel::of_build(), update::channel()].contains(&Channel::Prerelease)
}

pub fn check_on_start() {
   const ASKED: &str = "discord-prerelease.prompted";
   const WARNED: &str = "discord-prerelease.warned";

   let pins = match discord_pins::fetch_for(Channel::Prerelease) {
      Ok(pins) => pins,
      Err(err) => {
         log::info!("prerelease discord check: {err}");
         return;
      },
   };
   #[cfg(any(windows, target_os = "linux"))]
   crate::discord_update::check_here();
   let installed = discord_version::installed();
   match Startup::of(installed.as_deref(), &pins) {
      Startup::Current => {},
      Startup::Older(pin) => {
         let installed = installed.as_deref().unwrap_or("?");
         log::warn!(
            "prerelease discord check: running {installed}, prerelease needs {}",
            pin.version
         );
         let help = Help::with(&pin);
         if help == Help::Download && config::load().auto_update {
            download_quietly(pin);
         } else if discord_pins::once_per_pin(ASKED, &pin.version) {
            show(too_old(&pin, installed, help));
         }
      },
      Startup::Untested { installed, pin } => {
         log::warn!("prerelease discord check: running {installed}, tested with {pin}");
         if discord_pins::once_per_pin(WARNED, &pin) {
            let failed = health::snapshot().feature_failures().len();
            show(untested(&installed, &pin, failed));
         }
      },
   }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Help {
   Restart,
   Download,
   Other(Updater),
}

impl Help {
   fn with(pin: &PinnedBuild) -> Self {
      match builds::updater() {
         Updater::Velacord if builds::is_staged(&pin.version) => Self::Restart,
         Updater::Velacord => Self::Download,
         other => Self::Other(other),
      }
   }
}

fn sticky(title: &str, body: &str, actions: Vec<NoticeButton>) -> Notice {
   const YELLOW: u32 = 0xFFF0_B232;

   Notice {
      accent: Some(YELLOW),
      stays_for: None,
      actions,
      ..Notice::plain("Velacord", title, Some(body))
   }
}

fn show(notice: Notice) {
   const WINDOW_TIME: Duration = Duration::from_mins(1);

   let title = notice.title.clone();
   let body = notice.body.clone().unwrap_or_default();
   if notices::show_when_ready(notice, WINDOW_TIME).is_none() {
      let body = format!("{body} Open User Settings -> Velacord -> Updater.");
      phoenix_ui_desktop::notify(&title, Some(&body));
   }
}

fn too_old(pin: &PinnedBuild, installed: &str, help: Help) -> Notice {
   let version = &pin.version;
   let mut title = format!("Velacord Prerelease needs Discord {version}");
   let (body, action) = match help {
      Help::Restart => {
         (
            "It's downloaded. Restart Discord to install it, or switch back to Stable.".into(),
            Some(NoticeButton::new("Restart", true, install_discord)),
         )
      },
      Help::Download => {
         let wanted = pin.clone();
         let download = move || download(wanted.clone());
         title = format!("{title} ({:.0} MB)", pin.mb());
         (
            format!(
               "Discord {installed} is installed, and this prerelease is tested with {version}. \
                Download it, or switch back to Stable."
            ),
            Some(NoticeButton::new("Download", true, download)),
         )
      },
      Help::Other(updater) => {
         let first = updater.update_first(version);
         (
            format!("Discord {installed} is installed. {first} Or switch back to Stable."),
            None,
         )
      },
   };
   let back = NoticeButton::new("Switch to Stable", false, switch_to_stable);
   sticky(&title, &body, action.into_iter().chain([back]).collect())
}

fn untested(installed: &str, pin: &str, failed: usize) -> Notice {
   let patches = match failed {
      0 => String::new(),
      1 => " 1 patch is off on this Discord build.".into(),
      many => format!(" {many} patches are off on this Discord build."),
   };
   sticky(
      &format!("Discord {installed} isn't tested with this prerelease"),
      &format!(
         "Some features may be off. Velacord Prerelease is tested with Discord {pin}.{patches}"
      ),
      Vec::new(),
   )
}

#[cfg(any(windows, target_os = "linux"))]
mod own {
   use super::PinnedBuild;
   pub use crate::discord_update::restart as install_discord;
   use crate::{
      discord_prompt,
      discord_update::{
         self,
         DiscordRelease,
      },
   };

   pub fn download_quietly(pin: PinnedBuild) {
      discord_prompt::fetch(DiscordRelease::pinned(pin, None));
   }

   pub fn download(pin: PinnedBuild) {
      let is_free = !discord_update::busy();
      if is_free {
         discord_prompt::follow();
      }
      if !is_free || !discord_update::download_release(DiscordRelease::pinned(pin, None)) {
         phoenix_ui_desktop::toast("A Discord download is already running.");
      }
   }
}

#[cfg(target_os = "macos")]
mod own {
   use super::PinnedBuild;

   pub const fn install_discord() {}
   pub fn download_quietly(_: PinnedBuild) {}
   pub fn download(_: PinnedBuild) {}
}

use own::{
   download,
   download_quietly,
   install_discord,
};

fn switch_to_stable() {
   builds::discard_staged();
   switch(Channel::Stable);
}

pub fn switch_to_prerelease() {
   switch(Channel::Prerelease);
}

fn switch(channel: Channel) {
   if let Err(err) = config::save_channel(channel) {
      phoenix_ui_desktop::toast(&not_saved(&err));
      return;
   }
   Turn::begin(Gate::Idle);
   settings::refresh();
   let name = channel.label();
   let restart = NoticeButton::new("Restart", true, crate::restart_after_update);
   show(Notice {
      accent: None,
      ..sticky(
         &format!("Velacord switches to {name} when Discord restarts"),
         &format!("The launcher brings the {name} loader."),
         vec![restart],
      )
   });
}

#[cfg(test)]
mod tests {
   use super::{
      super::verdict::tests::pins,
      *,
   };

   const OLD: &str = "0.1.0.2498";
   const NEW: &str = "2.0.100825";
   const NEWER: &str = "2.0.100900";

   #[test]
   fn the_start_compares_discord_with_the_tested_build() {
      let pins = pins(NEW);
      let on = |installed| Startup::of(installed, &pins);
      let untested = |installed: &str| {
         Startup::Untested {
            installed: installed.into(),
            pin:       NEW.into(),
         }
      };
      assert_eq!(on(None), Startup::Current);
      assert_eq!(on(Some(NEW)), Startup::Current);
      assert_eq!(on(Some(OLD)), Startup::Older(pins.pin.clone().unwrap()));
      assert_eq!(on(Some(NEWER)), untested(NEWER));
      assert_eq!(on(Some("2.0.x")), untested("2.0.x"));
      assert_eq!(
         Startup::of(Some(OLD), &BuildList::default()),
         Startup::Current
      );
   }

   #[test]
   fn an_old_discord_offers_what_is_possible() {
      let pin = pins(NEW).pin.unwrap();
      let offered = |help| {
         let notice = too_old(&pin, OLD, help);
         assert!(notice.stays_for.is_none() && notice.accent.is_some());
         let actions = notice.actions.iter().map(|action| action.label.clone());
         (notice.title, actions.collect::<Vec<_>>())
      };
      let title = format!("Velacord Prerelease needs Discord {NEW}");
      let back = "Switch to Stable".to_owned();
      assert_eq!(
         offered(Help::Restart),
         (title.clone(), vec!["Restart".into(), back.clone()])
      );
      assert_eq!(
         offered(Help::Download),
         (format!("{title} (230 MB)"), vec![
            "Download".into(),
            back.clone()
         ])
      );
      assert_eq!(offered(Help::Other(Updater::Discord)), (title, vec![back]));
   }

   #[test]
   fn an_untested_discord_counts_what_is_off() {
      let body = |failed| untested(NEWER, NEW, failed).body.unwrap();
      let usual =
         format!("Some features may be off. Velacord Prerelease is tested with Discord {NEW}.");
      assert_eq!(body(0), usual);
      assert_eq!(
         body(1),
         format!("{usual} 1 patch is off on this Discord build.")
      );
      assert_eq!(
         body(4),
         format!("{usual} 4 patches are off on this Discord build.")
      );
   }
}
