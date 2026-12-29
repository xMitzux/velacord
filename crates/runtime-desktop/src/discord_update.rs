mod builds;
mod package;

#[cfg(windows)] use std::env;
use std::{
   sync::{
      Mutex,
      atomic::{
         AtomicBool,
         Ordering,
      },
   },
   thread,
   time::{
      Duration,
      Instant,
   },
};

use phoenix_runtime::{
   refresh_settings,
   update::Channel,
};

#[cfg(target_os = "linux")]
pub use self::package::managed_version;
#[cfg(windows)] pub use self::package::replaceable;
pub use self::{
   builds::{
      CatalogBuild,
      CatalogState,
      install_manifest,
      install_selected_manifest,
      known_manifests,
      manifests,
      parse_custom_manifest,
      refresh_manifests,
      select_manifest,
   },
   package::{
      can_download,
      is_staged,
   },
};
use crate::{
   channel_gate,
   config,
   discord_pins::{
      self,
      PinnedBuild,
      mb,
      parts,
   },
   discord_prompt,
   discord_version,
   recovery,
   switches::locked,
};

const BUSY_PAUSE: Duration = Duration::from_millis(500);

#[used]
static FETCHES_DISCORD: &str = "velacord-fetches-discord;";
static STATE: Mutex<State> = Mutex::new(State::Unchecked);
static CANCELED: AtomicBool = AtomicBool::new(false);

#[derive(Clone)]
pub struct DiscordRelease {
   pub version: String,
   pub label:   String,
   url:         String,
   sha256:      Option<String>,
   size:        u64,
   manual:      bool,
   switch:      Option<Channel>,
}

impl DiscordRelease {
   pub fn pinned(pin: PinnedBuild, switch: Option<Channel>) -> Self {
      Self {
         switch,
         manual: false,
         label: name(&pin.version),
         size: pin.size,
         sha256: Some(pin.sha256),
         url: pin.url,
         version: pin.version,
      }
   }

   #[cfg(target_os = "linux")]
   pub fn replacing(pin: PinnedBuild) -> Self {
      let mut new_discord = Self::pinned(pin, None);
      new_discord.manual = true;
      new_discord
   }

   pub const fn mb(&self) -> f64 {
      mb(self.size)
   }
}

fn name(version: &str) -> String {
   format!("Discord {version}")
}

#[derive(Clone)]
pub enum State {
   Unchecked,
   Checking,
   Current,
   #[cfg(target_os = "linux")]
   Unmanaged,
   #[cfg(windows)]
   ChannelInstall,
   Available(DiscordRelease),
   Downloading {
      new_discord: DiscordRelease,
      done:        u64,
      started:     Instant,
   },
   Unpacking(DiscordRelease),
   Ready(String),
   Failed(String),
}

impl State {
   const fn is_busy(&self) -> bool {
      matches!(
         self,
         Self::Checking | Self::Downloading { .. } | Self::Unpacking(_)
      )
   }

   fn failed(err: String) -> Self {
      log::warn!("discord update: {err}");
      Self::Failed(err)
   }

   fn starting(new_discord: DiscordRelease) -> Self {
      Self::Downloading {
         new_discord,
         done: 0,
         started: Instant::now(),
      }
   }
}

pub fn state() -> State {
   locked(&STATE).clone()
}

pub fn busy() -> bool {
   locked(&STATE).is_busy()
}

fn set(state: State) {
   discord_prompt::changed(&state);
   *locked(&STATE) = state;
   refresh_settings();
}

fn begin(first: State) -> bool {
   let mut state = locked(&STATE);
   if state.is_busy() {
      return false;
   }
   CANCELED.store(false, Ordering::Release);
   *state = first;
   true
}

pub fn cancel() {
   CANCELED.store(true, Ordering::Release);
}

fn canceled() -> bool {
   CANCELED.load(Ordering::Acquire)
}

pub fn check() {
   if begin(State::Checking) {
      thread::spawn(|| set(look()));
   }
}

pub fn check_here() -> Option<State> {
   begin(State::Checking).then(|| {
      let state = look();
      set(state.clone());
      state
   })
}

pub fn offer_on_start() -> bool {
   match check_here() {
      Some(State::Available(new_discord)) if config::load().auto_update => {
         discord_prompt::fetch(new_discord)
      },
      Some(State::Available(new_discord)) => discord_prompt::offer(&new_discord),
      Some(State::Ready(_)) | None => {},
      Some(_) => return false,
   }
   true
}

fn look() -> State {
   #[cfg(target_os = "linux")]
   if !package::is_managed() {
      return State::Unmanaged;
   }
   #[cfg(windows)]
   if channel_install() {
      return beside_discords_updater();
   }
   wanted().unwrap_or_else(State::failed)
}

fn wanted() -> Result<State, String> {
   if let Some(label) = package::picked_by_hand()? {
      return Ok(State::Ready(label));
   }
   let pins = discord_pins::fetch()?;
   let Some(pin) = pins.pin.filter(|_| package::replaceable()) else {
      return Ok(State::Current);
   };
   let version = parts(&pin.version).ok_or("discord.json has no valid Discord version")?;
   if running().is_some_and(|running| running >= version) {
      return Ok(State::Current);
   }
   Ok(on_offer(pin))
}

#[cfg(windows)]
fn beside_discords_updater() -> State {
   let pins = discord_pins::fetch().unwrap_or_else(|err| {
      log::warn!("discord pins: {err}");
      discord_pins::BuildList::default()
   });
   let is_newer = |pin: &PinnedBuild| {
      let version = parts(&pin.version);
      version.is_some_and(|version| running().is_some_and(|running| running < version))
   };
   pins
      .pin
      .filter(is_newer)
      .map_or(State::ChannelInstall, on_offer)
}

fn running() -> Option<Vec<u32>> {
   parts(&discord_version::installed()?)
}

fn on_offer(pin: PinnedBuild) -> State {
   if is_staged(&pin.version) {
      State::Ready(name(&pin.version))
   } else {
      State::Available(DiscordRelease::pinned(pin, None))
   }
}

#[cfg(windows)]
pub fn channel_install() -> bool {
   env::current_exe().is_ok_and(|exe| exe.parent().and_then(crate::channel::data_dir).is_some())
}

pub fn discard_staged() {
   package::discard();
   {
      let mut state = locked(&STATE);
      if state.is_busy() {
         return;
      }
      *state = State::Unchecked;
   }
   refresh_settings();
}

pub fn download() {
   if let State::Available(new_discord) = state() {
      download_release(new_discord);
   }
}

pub fn download_release(new_discord: DiscordRelease) -> bool {
   let started = start(&new_discord);
   if started {
      thread::spawn(move || run(new_discord));
   }
   started
}

pub fn stage_for_loader(step: &dyn Fn(String)) -> Result<(), String> {
   while busy() {
      step("Waiting for the Discord download...".to_owned());
      thread::sleep(BUSY_PAUSE);
   }
   let Some(State::Available(new_discord)) = check_here() else {
      return Ok(());
   };
   let discord = name(&new_discord.version);
   step(format!(
      "Downloading {discord} ({:.0} MB)...",
      new_discord.mb()
   ));
   if !start(&new_discord) {
      return Err("a Discord download started meanwhile, try again once it's done".to_owned());
   }
   run(new_discord).map_err(|err| format!("downloading {discord}: {err}"))
}

fn start(new_discord: &DiscordRelease) -> bool {
   let started = begin(State::starting(new_discord.clone()));
   if started {
      refresh_settings();
   }
   started
}

fn run(new_discord: DiscordRelease) -> Result<(), String> {
   let result = package::stage(&new_discord);
   let canceled = canceled();
   if let Some(channel) = new_discord.switch {
      channel_gate::staged(channel, &new_discord.version, &result, canceled);
   }
   let switching = new_discord.switch.is_some();
   set(match &result {
      Ok(()) if switching && !is_staged(&new_discord.version) => look(),
      Ok(()) => State::Ready(new_discord.label),
      Err(_) if canceled && switching => look(),
      Err(_) if canceled => State::Available(new_discord),
      Err(err) => State::failed(err.clone()),
   });
   result
}

pub fn restart() {
   recovery::refresh_launcher();
   if let Err(err) = recovery::restart() {
      log::warn!("discord update: restart: {err}");
      phoenix_ui_desktop::toast("Couldn't restart Discord. Close it and open it again.");
   }
}

pub fn describe(state: &State) -> (String, Option<f32>) {
   let installed = discord_version::installed();
   let pins = discord_pins::last().unwrap_or_default();
   let summary = pins.summary(installed.as_deref());
   let with_summary = |more: String| format!("{summary} {more}").trim_start().to_owned();
   let line = match state {
      State::Unchecked | State::Checking => {
         "Checking for the Discord build Velacord supports...".to_owned()
      },
      State::Current if summary.is_empty() => {
         let installed = installed.as_deref().unwrap_or("?");
         format!("Discord {installed} is up to date.")
      },
      State::Current => summary,
      #[cfg(target_os = "linux")]
      State::Unmanaged => with_summary(
         "Velacord updates Discord when it was installed with `curl -fsSL \
          https://assets.velacord.dev/plugins/install-discord.sh | sh`. An AppImage can't be \
          updated in place."
            .to_owned(),
      ),
      #[cfg(windows)]
      State::ChannelInstall => with_summary(
         "Discord's own updater picks this install's builds, so Velacord can't keep it on one it \
          has tested."
            .to_owned(),
      ),
      State::Available(new_discord) => with_summary(format!(
         "{} is a {:.0} MB download.",
         name(&new_discord.version),
         new_discord.mb()
      )),
      State::Downloading {
         new_discord,
         done,
         started,
      } => {
         let (done, all) = (mb(*done), new_discord.mb());
         let speed = done / started.elapsed().as_secs_f64().max(0.1);
         let line = format!(
            "Downloading {}: {done:.1} of {all:.1} MB ({speed:.1} MB/s)",
            new_discord.label
         );
         return (line, Some(share(done, all)));
      },
      State::Unpacking(new_discord) => {
         return (
            format!("Checked. Unpacking {}...", new_discord.label),
            Some(1.0),
         );
      },
      State::Ready(label) => {
         format!("{label} is downloaded. Restart Discord to install it.")
      },
      State::Failed(_) => {
         "Couldn't update Discord. Check your internet connection and try again.".to_owned()
      },
   };
   (line, None)
}

#[expect(clippy::cast_possible_truncation, reason = "a share from 0 to 1")]
fn share(done: f64, all: f64) -> f32 {
   (done / all.max(f64::EPSILON)) as f32
}

#[cfg(test)]
mod tests {
   use super::*;

   fn new_discord() -> DiscordRelease {
      DiscordRelease::pinned(
         PinnedBuild {
            version:  "2.0.100825".to_owned(),
            url:      "u".to_owned(),
            sha256:   "s".to_owned(),
            size:     200 << 20,
            previous: None,
         },
         None,
      )
   }

   #[test]
   fn only_one_job_runs_at_a_time() {
      for state in [
         State::Checking,
         State::starting(new_discord()),
         State::Unpacking(new_discord()),
      ] {
         assert!(state.is_busy());
      }
      for state in [
         State::Unchecked,
         State::Current,
         State::Available(new_discord()),
         State::Ready(String::new()),
         State::Failed(String::new()),
      ] {
         assert!(!state.is_busy());
      }
   }

   #[test]
   fn the_updater_page_says_how_far_a_download_is() {
      let started = Instant::now().checked_sub(Duration::from_secs(10)).unwrap();
      let half = State::Downloading {
         new_discord: new_discord(),
         done: 100 << 20,
         started,
      };
      let (line, share) = describe(&half);
      let start = "Downloading Discord 2.0.100825: 100.0 of 200.0 MB (";
      assert!(
         line.starts_with(start) && line.ends_with(" MB/s)"),
         "{line}"
      );
      let speed: f64 = line[start.len()..line.len() - 6].parse().unwrap();
      assert!(speed > 5.0 && speed <= 10.0, "{line}");
      assert_eq!(share, Some(0.5));

      let (line, share) = describe(&State::Unpacking(new_discord()));
      assert_eq!(line, "Checked. Unpacking Discord 2.0.100825...");
      assert_eq!(share, Some(1.0));
   }

   #[test]
   fn the_updater_page_says_what_can_be_done() {
      let line = |state: &State| {
         let (line, share) = describe(state);
         assert_eq!(share, None);
         line
      };
      assert!(
         line(&State::Available(new_discord()))
            .ends_with("Discord 2.0.100825 is a 200 MB download.")
      );
      assert_eq!(
         line(&State::Ready("Discord 1".to_owned())),
         "Discord 1 is downloaded. Restart Discord to install it."
      );
      assert_eq!(
         line(&State::Failed("why".to_owned())),
         "Couldn't update Discord. Check your internet connection and try again."
      );
      let first = line(&State::Unchecked);
      assert_eq!(first, "Checking for the Discord build Velacord supports...");
      assert_eq!(line(&State::Checking), first);
   }
}
