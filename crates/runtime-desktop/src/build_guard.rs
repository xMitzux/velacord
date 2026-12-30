use std::{
   sync::Mutex,
   thread,
};

use phoenix_runtime::{
   redraw_settings,
   update::Channel,
};

use crate::{
   config,
   discord_version,
   switches::locked,
   tested_builds::{
      self,
      PinnedBuild,
   },
};

mod startup;
mod verdict;

pub use startup::{
   go_to_prerelease,
   look_at_start,
   runs_prerelease,
};
use verdict::{
   Updater,
   Verdict,
   judge,
};

#[cfg(any(windows, target_os = "linux"))]
mod builds {
   use super::Updater;
   use crate::own_discord;
   pub use crate::own_discord::{
      busy,
      drop_ready,
      lies_ready,
   };

   pub fn updater() -> Updater {
      #[cfg(windows)]
      if own_discord::install_for_channel() {
         return Updater::Discord;
      }
      if own_discord::is_loadable() {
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

   pub const fn lies_ready(_: &str) -> bool {
      false
   }

   pub const fn drop_ready() {}
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Gate {
   #[default]
   Idle,
   Checking,
   Offer(PinnedBuild),
   #[cfg_attr(
      target_os = "macos",
      expect(
         dead_code,
         reason = "Discord builds are only downloaded on Windows and Linux"
      )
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
      match config::store_channel(channel) {
         Ok(()) => then,
         Err(err) => Self::Refused(tell_unsaved(&err)),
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
      redraw_settings();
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
      redraw_settings();
      true
   }
}

pub fn gate() -> Gate {
   Turn::current().1
}

pub fn request(target: Channel) {
   const BUSY: &str =
      "Discord is still being downloaded. Flip this switch again when it's finished.";

   let is_chosen = config::load().channel == target;
   if target == Channel::Stable && gate().pending() {
      cancel();
   } else if is_chosen {
   } else if target == Channel::Stable {
      let turn = Turn::begin(Gate::Idle);
      thread::spawn(move || return_to_stable(turn));
   } else if builds::busy() {
      Turn::begin(Gate::Refused(BUSY.into()));
   } else {
      let turn = Turn::begin(Gate::Checking);
      thread::spawn(move || check(turn, target));
   }
}

fn verdict_on(target: Channel) -> (Option<String>, Verdict) {
   let pins = tested_builds::load_pins_for(target);
   let installed = discord_version::installed();
   let verdict = judge(
      target,
      installed.as_deref(),
      pins.as_ref().map_err(String::as_str),
      builds::updater(),
      builds::lies_ready,
   );
   (installed, verdict)
}

fn check(turn: Turn, target: Channel) {
   let (installed, verdict) = verdict_on(target);
   log::info!(
      "channel switch: {} on Discord {}: {verdict:?}",
      target.name(),
      installed.as_deref().unwrap_or("?")
   );
   if turn.is_over() {
      return;
   }
   let gate = match verdict {
      Verdict::Download(pin) => {
         let (title, body) = words_of_offer(&pin);
         if turn.show(Gate::Offer(pin)) {
            offer_download(title, body);
         }
         return;
      },
      Verdict::Reject(why) => Gate::Refused(why),
      Verdict::Switch => Gate::saved(target, Gate::Idle),
      Verdict::AskSwitch { pin } => Gate::saved(target, stable_is_new(&pin)),
      Verdict::SwitchReady { pin } => {
         let ready = format!("Discord {pin} is here. The next restart installs it.");
         Gate::saved(target, Gate::Note(ready))
      },
   };
   turn.show(gate);
}

fn return_to_stable(turn: Turn) {
   if let Err(err) = config::store_channel(Channel::Stable) {
      turn.show(Gate::Refused(tell_unsaved(&err)));
      return;
   }
   builds::drop_ready();
   let (_, verdict) = verdict_on(Channel::Stable);
   turn.show(match verdict {
      Verdict::AskSwitch { pin } => stable_is_new(&pin),
      _ => Gate::Idle,
   });
}

fn tell_unsaved(err: &str) -> String {
   log::warn!("the channel couldn't be saved: {err}");
   "Couldn't save the update channel. Please try again.".into()
}

fn name_on_disk() -> String {
   discord_version::installed().unwrap_or_else(|| "?".into())
}

fn stable_is_new(pin: &str) -> Gate {
   let installed = name_on_disk();
   Gate::Note(format!(
      "Stable was tried with Discord {pin}, and you already have {installed}. A few features \
       might stay off until Stable catches up, because Velacord never puts an older Discord back."
   ))
}

pub fn words_of_offer(pin: &PinnedBuild) -> (String, String) {
   let PinnedBuild { version, .. } = pin;
   let title = format!("Prerelease runs on Discord {version} ({:.0} MB)", pin.mb());
   let body = format!(
      "You have Discord {}. Velacord stays on Stable while Discord {version} downloads, and one \
       restart then brings both.",
      name_on_disk()
   );
   (title, body)
}

#[cfg(any(windows, target_os = "linux"))]
fn offer_download(title: String, body: String) {
   use crate::restart_question as prompt;

   thread::spawn(move || {
      let answer = prompt::ask(&title, &body, &["Download", "Cancel"]);
      if answer == prompt::Answer::Pressed(0) {
         download();
      } else if let prompt::Answer::Pressed(_) = answer {
         cancel();
      }
   });
}

#[cfg(target_os = "macos")]
fn offer_download(_: String, _: String) {}

#[cfg(any(windows, target_os = "linux"))]
pub fn download() {
   use crate::own_discord::{
      DiscordRelease,
      download_release,
   };

   const BUSY: &str = "Discord is still being downloaded. Try once more when it's finished.";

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
      Gate::Preparing(_) => crate::own_discord::cancel(),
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
            "Discord {version} couldn't be downloaded: {err}. You stay on Stable."
         ))
      },
      Ok(()) => {
         let ready = format!(
            "Discord {version} is here. One restart installs it together with Velacord {}.",
            channel.label()
         );
         match Gate::saved(channel, Gate::Note(ready)) {
            Gate::Refused(why) => {
               builds::drop_ready();
               Gate::Refused(format!("{why} The file was deleted again."))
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
