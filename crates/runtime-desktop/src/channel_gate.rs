use std::{
   sync::Mutex,
   thread,
};

use phoenix_runtime::{
   refresh_settings,
   update::Channel,
};

use crate::{
   config,
   discord_pins::{
      self,
      PinnedBuild,
   },
   discord_version,
   switches::locked,
};

mod startup;
mod verdict;

pub use startup::{
   check_on_start,
   on_prerelease,
   switch_to_prerelease,
};
use verdict::{
   Updater,
   Verdict,
   judge,
};

#[cfg(any(windows, target_os = "linux"))]
mod builds {
   use super::Updater;
   use crate::discord_update;
   pub use crate::discord_update::{
      busy,
      discard_staged,
      is_staged,
   };

   pub fn updater() -> Updater {
      #[cfg(windows)]
      if discord_update::channel_install() {
         return Updater::Discord;
      }
      if discord_update::can_download() {
         Updater::Velacord
      } else {
         Updater::Unmanaged
      }
   }
}

#[cfg(target_os = "macos")]
mod builds {
   use super::Updater;

   pub const fn updater() -> Updater {
      Updater::Discord
   }

   pub const fn busy() -> bool {
      false
   }

   pub const fn is_staged(_: &str) -> bool {
      false
   }

   pub const fn discard_staged() {}
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Gate {
   #[default]
   Idle,
   Checking,
   Offer(PinnedBuild),
   #[cfg_attr(
      target_os = "macos",
      expect(dead_code, reason = "only Windows and Linux download Discord builds")
   )]
   Preparing(PinnedBuild),
   Refused(String),
   Note(String),
}

impl Gate {
   pub const fn pending(&self) -> bool {
      matches!(self, Self::Checking | Self::Offer(_) | Self::Preparing(_))
   }

   fn saved(channel: Channel, then: Self) -> Self {
      match config::save_channel(channel) {
         Ok(()) => then,
         Err(err) => Self::Refused(not_saved(&err)),
      }
   }
}

static NOW: Mutex<(Turn, Gate)> = Mutex::new((Turn(0), Gate::Idle));

#[derive(Clone, Copy, PartialEq, Eq)]
struct Turn(u64);

impl Turn {
   fn begin(gate: Gate) -> Self {
      let mut now = locked(&NOW);
      now.0.0 += 1;
      now.1 = gate;
      let turn = now.0;
      drop(now);
      refresh_settings();
      turn
   }

   fn current() -> (Self, Gate) {
      locked(&NOW).clone()
   }

   fn is_over(self) -> bool {
      locked(&NOW).0 != self
   }

   fn show(self, gate: Gate) -> bool {
      let mut now = locked(&NOW);
      if now.0 != self {
         return false;
      }
      now.1 = gate;
      drop(now);
      refresh_settings();
      true
   }
}

pub fn gate() -> Gate {
   Turn::current().1
}

pub fn request(target: Channel) {
   const BUSY: &str = "A Discord download is running. Turn this on again once it's done.";

   let is_chosen = config::load().channel == target;
   if target == Channel::Stable && gate().pending() {
      cancel();
   } else if is_chosen {
   } else if target == Channel::Stable {
      let turn = Turn::begin(Gate::Idle);
      thread::spawn(move || back_to_stable(turn));
   } else if builds::busy() {
      Turn::begin(Gate::Refused(BUSY.into()));
   } else {
      let turn = Turn::begin(Gate::Checking);
      thread::spawn(move || check(turn, target));
   }
}

fn verdict_on(target: Channel) -> (Option<String>, Verdict) {
   let pins = discord_pins::fetch_for(target);
   let installed = discord_version::installed();
   let verdict = judge(
      target,
      installed.as_deref(),
      pins.as_ref().map_err(String::as_str),
      builds::updater(),
      builds::is_staged,
   );
   (installed, verdict)
}

fn check(turn: Turn, target: Channel) {
   let (installed, verdict) = verdict_on(target);
   log::info!(
      "update channel: {} with Discord {}: {verdict:?}",
      target.name(),
      installed.as_deref().unwrap_or("?")
   );
   if turn.is_over() {
      return;
   }
   let gate = match verdict {
      Verdict::Download(pin) => {
         let (title, body) = offer_text(&pin);
         if turn.show(Gate::Offer(pin)) {
            ask_download(title, body);
         }
         return;
      },
      Verdict::Reject(why) => Gate::Refused(why),
      Verdict::Switch => Gate::saved(target, Gate::Idle),
      Verdict::AskSwitch { pin } => Gate::saved(target, untested_stable(&pin)),
      Verdict::SwitchReady { pin } => {
         let ready = format!("Discord {pin} is downloaded. Restart Discord to install it.");
         Gate::saved(target, Gate::Note(ready))
      },
   };
   turn.show(gate);
}

fn back_to_stable(turn: Turn) {
   if let Err(err) = config::save_channel(Channel::Stable) {
      turn.show(Gate::Refused(not_saved(&err)));
      return;
   }
   builds::discard_staged();
   let (_, verdict) = verdict_on(Channel::Stable);
   turn.show(match verdict {
      Verdict::AskSwitch { pin } => untested_stable(&pin),
      _ => Gate::Idle,
   });
}

fn not_saved(err: &str) -> String {
   log::warn!("channel not saved: {err}");
   "Couldn't save the update channel. Please try again.".into()
}

fn installed_name() -> String {
   discord_version::installed().unwrap_or_else(|| "?".into())
}

fn untested_stable(pin: &str) -> Gate {
   let installed = installed_name();
   Gate::Note(format!(
      "Stable is tested with Discord {pin}, older than the installed {installed}, so some \
       features may be off until Stable catches up. Velacord never downgrades Discord."
   ))
}

pub fn offer_text(pin: &PinnedBuild) -> (String, String) {
   let PinnedBuild { version, .. } = pin;
   let title = format!("Prerelease needs Discord {version} ({:.0} MB)", pin.mb());
   let body = format!(
      "Discord {} is installed. Velacord stays on Stable until Discord {version} is downloaded \
       and checked, and the next restart installs both.",
      installed_name()
   );
   (title, body)
}

#[cfg(any(windows, target_os = "linux"))]
fn ask_download(title: String, body: String) {
   use crate::discord_prompt::{
      Answer,
      ask,
   };

   thread::spawn(move || {
      match ask(&title, &body, &["Download", "Cancel"]) {
         Answer::Pressed(0) => download(),
         Answer::Pressed(_) => cancel(),
         Answer::Closed | Answer::NotShown => {},
      }
   });
}

#[cfg(target_os = "macos")]
fn ask_download(_: String, _: String) {}

#[cfg(any(windows, target_os = "linux"))]
pub fn download() {
   use crate::discord_update::{
      DiscordRelease,
      download_release,
   };

   const BUSY: &str = "A Discord download is running. Try again once it's done.";

   if let (turn, Gate::Offer(pin)) = Turn::current() {
      turn.show(Gate::Preparing(pin.clone()));
      if !download_release(DiscordRelease::pinned(pin, Some(Channel::Prerelease))) {
         turn.show(Gate::Refused(BUSY.into()));
      }
   }
}

#[cfg(target_os = "macos")]
pub const fn download() {}

pub fn cancel() {
   match gate() {
      Gate::Idle => {},
      #[cfg(any(windows, target_os = "linux"))]
      Gate::Preparing(_) => crate::discord_update::cancel(),
      _ => {
         Turn::begin(Gate::Idle);
      },
   }
}

#[cfg(any(windows, target_os = "linux"))]
pub fn staged(channel: Channel, version: &str, result: &Result<(), String>, canceled: bool) {
   let (turn, _) = Turn::current();
   let gate = match result {
      Err(_) if canceled => Gate::Idle,
      Err(err) => {
         Gate::Refused(format!(
            "Discord {version} didn't download: {err}. Velacord stays on Stable."
         ))
      },
      Ok(()) => {
         let ready = format!(
            "Discord {version} is downloaded. Restart Discord to install it with Velacord {}.",
            channel.label()
         );
         match Gate::saved(channel, Gate::Note(ready)) {
            Gate::Refused(why) => {
               builds::discard_staged();
               Gate::Refused(format!("{why} The download was removed."))
            },
            saved => saved,
         }
      },
   };
   turn.show(gate);
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn only_the_newest_turn_may_speak() {
      let first = Turn::begin(Gate::Checking);
      assert!(gate().pending() && !first.is_over());
      let second = Turn::begin(Gate::Checking);
      assert!(first.is_over());
      assert!(!first.show(Gate::Note("late".into())));
      assert_eq!(gate(), Gate::Checking);
      assert!(second.show(Gate::Note("done".into())));
      assert!(!gate().pending());
      cancel();
      assert_eq!(gate(), Gate::Idle);
      assert!(second.is_over());
   }
}
