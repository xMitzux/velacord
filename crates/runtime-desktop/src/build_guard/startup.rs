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
   tell_unsaved,
};
use crate::{
   config,
   discord_version,
   health,
   notices::{
      self,
      Notice,
      NoticeButton,
   },
   settings,
   tested_builds::{
      self,
      BuildList,
      PinnedBuild,
      parts,
   },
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

pub fn runs_prerelease() -> bool {
   [Channel::belonging_to_build(), update::channel()].contains(&Channel::Prerelease)
}

pub fn look_at_start() {
   const ASKED: &str = "discord-prerelease.prompted";
   const WARNED: &str = "discord-prerelease.warned";

   let pins = match tested_builds::load_pins_for(Channel::Prerelease) {
      Ok(pins) => pins,
      Err(err) => {
         log::info!("build check for Prerelease: {err}");
         return;
      },
   };
   #[cfg(any(windows, target_os = "linux"))]
   crate::own_discord::look_here();
   let installed = discord_version::installed();
   match Startup::of(installed.as_deref(), &pins) {
      Startup::Current => {},
      Startup::Older(pin) => {
         let installed = installed.as_deref().unwrap_or("?");
         log::warn!(
            "build check: Discord {installed} is too old for Prerelease, it needs {}",
            pin.version
         );
         let help = Help::with(&pin);
         if help == Help::Download && config::load().auto_update {
            download_quietly(pin);
         } else if tested_builds::first_time_for_pin(ASKED, &pin.version) {
            show(too_old(&pin, installed, help));
         }
      },
      Startup::Untested { installed, pin } => {
         log::warn!(
            "build check: Discord {installed} differs from {pin}, the one Prerelease was tried \
             with"
         );
         if tested_builds::first_time_for_pin(WARNED, &pin) {
            let failed = health::snapshot().broken_features().len();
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
         Updater::Velacord if builds::lies_ready(&pin.version) => Self::Restart,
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
   if notices::show_once_possible(notice, WINDOW_TIME).is_none() {
      let body = format!("{body} The Updater page in Velacord's settings has it.");
      phoenix_ui_desktop::notify(&title, Some(&body));
   }
}

fn too_old(pin: &PinnedBuild, installed: &str, help: Help) -> Notice {
   let version = &pin.version;
   let mut title = format!("This prerelease only runs on Discord {version}");
   let (body, action) = match help {
      Help::Restart => {
         (
            "The download is done. A restart of Discord puts it in place, or go back to Stable."
               .into(),
            Some(NoticeButton::new("Restart", true, install_discord)),
         )
      },
      Help::Download => {
         let wanted = pin.clone();
         let download = move || download(wanted.clone());
         title = format!("{title} ({:.0} MB)", pin.mb());
         (
            format!(
               "You have Discord {installed}, but this prerelease was tried with {version}. Get \
                that build, or go back to Stable."
            ),
            Some(NoticeButton::new("Download", true, download)),
         )
      },
      Help::Other(updater) => {
         let first = updater.words_for_update(version);
         (
            format!("You have Discord {installed}. {first} You can also go back to Stable."),
            None,
         )
      },
   };
   let back = NoticeButton::new("Back to Stable", false, go_to_stable);
   sticky(&title, &body, action.into_iter().chain([back]).collect())
}

fn untested(installed: &str, pin: &str, failed: usize) -> Notice {
   let title = format!("This prerelease wasn't tried with Discord {installed}");
   let mut body =
      format!("A few features might stay off. This prerelease was tried with Discord {pin}.");
   if failed > 0 {
      let off = if failed == 1 { "patch" } else { "patches" };
      body = format!("{body} This Discord also turns off {failed} {off}.");
   }
   sticky(&title, &body, Vec::new())
}

#[cfg(any(windows, target_os = "linux"))]
mod own {
   use super::PinnedBuild;
   pub use crate::own_discord::restart as install_discord;
   use crate::{
      own_discord::{
         self,
         DiscordRelease,
      },
      restart_question,
   };

   pub fn download_quietly(pin: PinnedBuild) {
      restart_question::fetch(DiscordRelease::pinned(pin, None));
   }

   pub fn download(pin: PinnedBuild) {
      let is_free = !own_discord::busy();
      if is_free {
         restart_question::follow();
      }
      if !is_free || !own_discord::download_release(DiscordRelease::pinned(pin, None)) {
         phoenix_ui_desktop::toast("Discord is already being downloaded.");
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

fn go_to_stable() {
   builds::drop_ready();
   switch(Channel::Stable);
}

pub fn go_to_prerelease() {
   switch(Channel::Prerelease);
}

fn switch(channel: Channel) {
   if let Err(err) = config::store_channel(channel) {
      phoenix_ui_desktop::toast(&tell_unsaved(&err));
      return;
   }
   Turn::begin(Gate::Idle);
   settings::refresh();
   let name = channel.label();
   let restart = NoticeButton::new("Restart", true, crate::restart_for_update);
   show(Notice {
      accent: None,
      ..sticky(
         &format!("The next Discord start runs Velacord {name}"),
         &format!("Velacord's starter loads {name} then."),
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
      let title = format!("This prerelease only runs on Discord {NEW}");
      let back = "Back to Stable".to_owned();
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
         format!("A few features might stay off. This prerelease was tried with Discord {NEW}.");
      assert_eq!(body(0), usual);
      assert_eq!(
         body(1),
         format!("{usual} This Discord also turns off 1 patch.")
      );
      assert_eq!(
         body(4),
         format!("{usual} This Discord also turns off 4 patches.")
      );
   }
}
