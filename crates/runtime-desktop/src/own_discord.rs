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
   redraw_settings,
   update::Channel,
};

#[cfg(windows)] pub use self::package::replaceable;
#[cfg(target_os = "linux")]
pub use self::package::version_in_place;
pub use self::{
   builds::{
      CatalogBuild,
      ListState,
      choose_build,
      install_build,
      install_chosen_build,
      known_builds,
      manifests,
      read_own_build,
      reload_builds,
   },
   package::{
      is_loadable,
      lies_ready,
   },
};
use crate::{
   build_guard,
   config,
   discord_version,
   recovery,
   restart_question,
   switches::locked,
   tested_builds::{
      self,
      PinnedBuild,
      mb,
      parts,
   },
};

const BUSY_PAUSE: Duration = Duration::from_millis(500);

#[used]
static LOADS_DISCORD: &str = "velacord-fetches-discord;";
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
      log::warn!("trouble with updating Discord: {err}");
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
   restart_question::changed(&state);
   *locked(&STATE) = state;
   redraw_settings();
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

pub fn look_here() -> Option<State> {
   begin(State::Checking).then(|| {
      let state = look();
      set(state.clone());
      state
   })
}

pub fn propose_at_start() -> bool {
   match look_here() {
      Some(State::Available(new_discord)) if config::load().auto_update => {
         restart_question::fetch(new_discord)
      },
      Some(State::Available(new_discord)) => restart_question::offer(&new_discord),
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
   if install_for_channel() {
      return beside_discords_updater();
   }
   wanted().unwrap_or_else(State::failed)
}

fn wanted() -> Result<State, String> {
   if let Some(label) = package::picked_by_hand()? {
      return Ok(State::Ready(label));
   }
   let pins = tested_builds::fetch()?;
   let Some(pin) = pins.pin.filter(|_| package::replaceable()) else {
      return Ok(State::Current);
   };
   let version = parts(&pin.version).ok_or("no usable Discord version in discord.json")?;
   if running().is_some_and(|running| running >= version) {
      return Ok(State::Current);
   }
   Ok(on_offer(pin))
}

#[cfg(windows)]
fn beside_discords_updater() -> State {
   let pins = tested_builds::fetch().unwrap_or_else(|err| {
      log::warn!("trouble with the tested builds: {err}");
      tested_builds::BuildList::default()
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
   if lies_ready(&pin.version) {
      State::Ready(name(&pin.version))
   } else {
      State::Available(DiscordRelease::pinned(pin, None))
   }
}

#[cfg(windows)]
pub fn install_for_channel() -> bool {
   env::current_exe().is_ok_and(|exe| {
      exe.parent()
         .and_then(crate::channel::folder_for_data)
         .is_some()
   })
}

pub fn drop_ready() {
   package::discard();
   {
      let mut state = locked(&STATE);
      if state.is_busy() {
         return;
      }
      *state = State::Unchecked;
   }
   redraw_settings();
}

pub fn download() {
   if let State::Available(new_discord) = state() {
      download_release(new_discord);
   }
}

pub fn download_release(new_discord: DiscordRelease) -> bool {
   let job = Job::begin(new_discord);
   job.map(|job| thread::spawn(move || job.run())).is_some()
}

pub fn leave_for_loader(step: &dyn Fn(String)) -> Result<(), String> {
   while busy() {
      step("Discord is still downloading...".to_owned());
      thread::sleep(BUSY_PAUSE);
   }
   if let Some(State::Available(new_discord)) = look_here() {
      let (discord, mb) = (name(&new_discord.version), new_discord.mb());
      step(format!("Getting {discord}, {mb:.0} MB..."));
      Job::begin(new_discord)
         .ok_or("another Discord download began first, try once more when it's finished")?
         .run()
         .map_err(|err| format!("downloading {discord}: {err}"))?;
   }
   Ok(())
}

struct Job(DiscordRelease);

impl Job {
   fn begin(new_discord: DiscordRelease) -> Option<Self> {
      begin(State::starting(new_discord.clone())).then(|| {
         redraw_settings();
         Self(new_discord)
      })
   }

   fn run(self) -> Result<(), String> {
      let Self(new_discord) = self;
      let result = package::stage(&new_discord);
      let canceled = canceled();
      let switch = new_discord.switch;
      if let Some(channel) = switch {
         build_guard::staged(channel, &new_discord.version, &result, canceled);
      }
      let try_again_after = switch.is_some()
         && match &result {
            Ok(()) => !lies_ready(&new_discord.version),
            Err(_) => canceled,
         };
      set(match &result {
         _ if try_again_after => look(),
         Ok(()) => State::Ready(new_discord.label),
         Err(_) if canceled => State::Available(new_discord),
         Err(err) => State::failed(err.clone()),
      });
      result
   }
}

pub fn restart() {
   recovery::renew_launcher();
   if let Err(err) = recovery::restart() {
      log::warn!("Discord download: the restart failed: {err}");
      phoenix_ui_desktop::toast("Couldn't restart Discord. Close it and open it again.");
   }
}

pub fn describe(state: &State) -> (String, Option<f32>) {
   let installed = discord_version::installed();
   let pins = tested_builds::last().unwrap_or_default();
   let summary = pins.summary(installed.as_deref());
   let with_summary = |more: String| format!("{summary} {more}").trim_start().to_owned();
   let line = match state {
      State::Unchecked | State::Checking => {
         "Looking up which Discord Velacord was tried with...".to_owned()
      },
      State::Current if summary.is_empty() => {
         let installed = installed.as_deref().unwrap_or("?");
         format!("You already have Discord {installed}.")
      },
      State::Current => summary,
      #[cfg(target_os = "linux")]
      State::Unmanaged => with_summary(
         "Velacord can update a Discord that came from `curl -fsSL https://assets.velacord.dev/plugins/install-discord.sh | sh`. An AppImage has to be replaced by hand."
            .to_owned(),
      ),
      #[cfg(windows)]
      State::ChannelInstall => with_summary(
         "This Discord updates itself, so Velacord can't hold it on a build it was tried with."
            .to_owned(),
      ),
      State::Available(new_discord) => with_summary(format!(
         "Downloading {} takes {:.0} MB.",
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
            "{}: {done:.1} / {all:.1} MB at {speed:.1} MB/s",
            new_discord.label
         );
         return (line, Some(share(done, all)));
      },
      State::Unpacking(new_discord) => {
         return (
            format!("The download is fine, unpacking {}...", new_discord.label),
            Some(1.0),
         );
      },
      State::Ready(label) => {
         format!("{label} is here. The next restart installs it.")
      },
      State::Failed(_) => {
         "Couldn't update Discord. Check your internet connection and try again.".to_owned()
      },
   };
   (line, None)
}

#[expect(clippy::cast_possible_truncation, reason = "a share between 0 and 1")]
fn share(done: f64, all: f64) -> f32 {
   (done / all.max(f64::EPSILON)) as f32
}

#[cfg(test)]
mod tests {
   use super::*;

   fn new_discord() -> DiscordRelease {
      let pin = r#"{"version":"2.0.100825","url":"u","sha256":"5e","size":209715200}"#;
      DiscordRelease::pinned(serde_json::from_str(pin).unwrap(), None)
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
      let start = "Discord 2.0.100825: 100.0 / 200.0 MB at ";
      assert!(line.starts_with(start) && line.ends_with(" MB/s"), "{line}");
      let speed: f64 = line[start.len()..line.len() - 5].parse().unwrap();
      assert!(speed > 5.0 && speed <= 10.0, "{line}");
      assert_eq!(share, Some(0.5));

      let (line, share) = describe(&State::Unpacking(new_discord()));
      assert_eq!(
         line,
         "The download is fine, unpacking Discord 2.0.100825..."
      );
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
            .ends_with("Downloading Discord 2.0.100825 takes 200 MB.")
      );
      assert_eq!(
         line(&State::Ready("Discord 1".to_owned())),
         "Discord 1 is here. The next restart installs it."
      );
      assert_eq!(
         line(&State::Failed("why".to_owned())),
         "Couldn't update Discord. Check your internet connection and try again."
      );
      let first = line(&State::Unchecked);
      assert_eq!(first, "Looking up which Discord Velacord was tried with...");
      assert_eq!(line(&State::Checking), first);
   }
}
