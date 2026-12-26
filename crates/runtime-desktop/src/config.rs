use std::{
   path::PathBuf,
   sync::{
      Mutex,
      PoisonError,
   },
};

use phoenix_runtime::update::Channel;
use phoenix_ui_desktop::Autostart;

pub const FRAMES: [u16; 3] = [60, 30, 15];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[expect(clippy::struct_excessive_bools, reason = "the config's keys are flags")]
pub struct LauncherConfig {
   pub onboarded:          bool,
   pub auto_start:         bool,
   pub start_minimized:    bool,
   pub auto_update:        bool,
   pub low_memory:         bool,
   pub front_frames:       u16,
   pub behind_frames:      u16,
   pub patch_build_expiry: bool,
   pub developer_mode:     bool,
   pub channel:            Channel,
}

impl Default for LauncherConfig {
   fn default() -> Self {
      Self {
         onboarded:          false,
         auto_start:         true,
         start_minimized:    false,
         auto_update:        true,
         low_memory:         true,
         front_frames:       0,
         behind_frames:      0,
         patch_build_expiry: true,
         developer_mode:     false,
         channel:            Channel::Stable,
      }
   }
}

impl LauncherConfig {
   #[must_use]
   pub fn parse(text: &str) -> Self {
      let mut config = Self::default();
      for line in text.lines() {
         let Some((key, value)) = line.split_once('=') else {
            continue;
         };
         if key.trim() == "channel" {
            config.channel = Channel::parse(value).unwrap_or_default();
            continue;
         }
         if let Some(frames) = config.frames(key.trim()) {
            *frames = value
               .trim()
               .parse()
               .ok()
               .filter(|frames| FRAMES.contains(frames))
               .unwrap_or(0);
            continue;
         }
         let value = match value.trim() {
            "true" => true,
            "false" => false,
            _ => continue,
         };
         match key.trim() {
            "onboarded" => config.onboarded = value,
            "auto_start" => config.auto_start = value,
            "start_minimized" => config.start_minimized = value,
            "auto_update" => config.auto_update = value,
            "low_memory" => config.low_memory = value,
            "patch_build_expiry" => config.patch_build_expiry = value,
            "developer_mode" => config.developer_mode = value,
            _ => {},
         }
      }
      config
   }

   fn frames(&mut self, key: &str) -> Option<&mut u16> {
      match key {
         "front_frames" => Some(&mut self.front_frames),
         "behind_frames" => Some(&mut self.behind_frames),
         _ => None,
      }
   }

   #[must_use]
   pub fn render(self) -> String {
      let mut text = format!(
         "onboarded={}\nauto_start={}\nstart_minimized={}\nauto_update={}\nlow_memory={}\nfront_frames={}\nbehind_frames={}\npatch_build_expiry={}\ndeveloper_mode={}\n",
         self.onboarded,
         self.auto_start,
         self.start_minimized,
         self.auto_update,
         self.low_memory,
         self.front_frames,
         self.behind_frames,
         self.patch_build_expiry,
         self.developer_mode
      );
      text.push_str("channel=");
      text.push_str(self.channel.name());
      text.push('\n');
      text
   }

   const fn autostart(self) -> Autostart {
      match (self.auto_start, self.start_minimized) {
         (false, _) => Autostart::Disabled,
         (true, false) => Autostart::Normal,
         (true, true) => Autostart::Minimized,
      }
   }
}

fn path() -> Option<PathBuf> {
   phoenix_runtime::state().map(|state| state.home.join("launcher.conf"))
}

#[must_use]
pub fn read(home: &std::path::Path) -> Option<LauncherConfig> {
   match std::fs::read_to_string(home.join("launcher.conf")) {
      Ok(text) => Some(LauncherConfig::parse(&text)),
      Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
         Some(LauncherConfig::default())
      },
      Err(_) => None,
   }
}

static CURRENT: Mutex<Option<LauncherConfig>> = Mutex::new(None);

static SAVE: Mutex<()> = Mutex::new(());

static UNREADABLE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn load() -> LauncherConfig {
   let mut current = CURRENT.lock().unwrap_or_else(PoisonError::into_inner);
   known(&mut current, path().is_some(), load_from_disk)
}

fn known(
   current: &mut Option<LauncherConfig>,
   started: bool,
   read: impl FnOnce() -> LauncherConfig,
) -> LauncherConfig {
   if started {
      *current.get_or_insert_with(read)
   } else {
      current.unwrap_or_default()
   }
}

fn load_from_disk() -> LauncherConfig {
   path().map_or_else(LauncherConfig::default, |path| {
      match std::fs::read_to_string(&path) {
         Ok(text) => LauncherConfig::parse(&text),
         Err(err) if err.kind() == std::io::ErrorKind::NotFound => LauncherConfig::default(),
         Err(err) => {
            log::warn!("launcher.conf could not be read: {err}");
            UNREADABLE.store(true, std::sync::atomic::Ordering::Relaxed);
            LauncherConfig::default()
         },
      }
   })
}

pub fn update(change: impl FnOnce(&mut LauncherConfig)) {
   let mut current = CURRENT.lock().unwrap_or_else(PoisonError::into_inner);
   change(current.get_or_insert_with(load_from_disk));
}

fn save() -> Result<(), String> {
   let _writing = SAVE.lock().unwrap_or_else(PoisonError::into_inner);
   let config = load();
   if UNREADABLE.load(std::sync::atomic::Ordering::Relaxed) {
      return Err("launcher.conf could not be read, leaving it untouched".to_owned());
   }
   let path = path().ok_or("the runtime has not started")?;
   let tmp = path.with_extension("conf.tmp");
   std::fs::write(&tmp, config.render())
      .and_then(|()| std::fs::rename(&tmp, &path))
      .map_err(|err| format!("{}: {err}", path.display()))?;
   phoenix_ui_desktop::set_autostart(config.autostart()).map_err(|err| err.to_string())
}

pub fn save_channel(channel: Channel) -> Result<(), String> {
   let before = load().channel;
   update(|config| config.channel = channel);
   save().inspect_err(|_| update(|config| config.channel = before))?;
   log::info!("update channel: {} from the next start", channel.name());
   Ok(())
}

pub fn save_or_report() {
   if let Err(err) = save() {
      log::warn!("launcher.conf: {err}");
      phoenix_ui_desktop::toast("Couldn't save Velacord's startup settings. Try again.");
   }
}

#[cfg(test)]
mod tests {
   use super::{
      Channel,
      LauncherConfig,
      known,
   };

   #[test]
   fn settings_asked_for_too_early_are_read_again_after_the_start() {
      let saved = LauncherConfig {
         onboarded: true,
         behind_frames: 30,
         ..LauncherConfig::default()
      };
      let mut current = None;
      assert_eq!(known(&mut current, false, || saved), LauncherConfig::default());
      assert_eq!(current, None);
      assert_eq!(known(&mut current, true, || saved), saved);
      assert_eq!(known(&mut current, false, LauncherConfig::default), saved);
   }

   #[test]
   fn missing_file_means_defaults() {
      assert_eq!(LauncherConfig::parse(""), LauncherConfig::default());
      let defaults = LauncherConfig::default();
      assert!(
         !defaults.onboarded
            && defaults.auto_start
            && !defaults.start_minimized
            && defaults.auto_update
            && defaults.low_memory
            && defaults.front_frames == 0
            && defaults.behind_frames == 0
            && defaults.patch_build_expiry
            && !defaults.developer_mode
            && defaults.channel == Channel::Stable
      );
   }

   #[test]
   fn round_trips_and_skips_junk() {
      let config = LauncherConfig {
         onboarded:          true,
         auto_start:         false,
         start_minimized:    true,
         auto_update:        false,
         low_memory:         false,
         front_frames:       60,
         behind_frames:      15,
         patch_build_expiry: false,
         developer_mode:     true,
         channel:            Channel::Prerelease,
      };
      assert_eq!(LauncherConfig::parse(&config.render()), config);
      let parsed = LauncherConfig::parse(
         "# comment\r\nauto_update = false\r\nonboarded=yes\nother=true\nauto_start\n",
      );
      assert_eq!(parsed, LauncherConfig {
         auto_update: false,
         ..LauncherConfig::default()
      });
      assert_eq!(
         LauncherConfig::parse("channel = prerelease\r\n").channel,
         Channel::Prerelease
      );
      assert_eq!(
         LauncherConfig::parse("channel=nightly\n").channel,
         Channel::Stable
      );
      assert_eq!(
         LauncherConfig::parse("front_frames=1\nbehind_frames = 30\n"),
         LauncherConfig {
            behind_frames: 30,
            ..LauncherConfig::default()
         }
      );
   }
}
