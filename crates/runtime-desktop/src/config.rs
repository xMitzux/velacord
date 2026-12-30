use std::{
   fmt::{
      self,
      Display,
      Formatter,
   },
   fs,
   io::{
      self,
      ErrorKind,
   },
   path::{
      Path,
      PathBuf,
   },
   sync::Mutex,
};

use phoenix_runtime::{
   update::Channel,
   whole_file,
};
use phoenix_ui_desktop::Autostart;

use crate::switches::locked;

const FILE: &str = "launcher.conf";

pub const FRAMES: [u16; 3] = [60, 30, 15];

const KEYS: [&str; 10] = [
   "onboarded",
   "auto_start",
   "start_minimized",
   "auto_update",
   "low_memory",
   "front_frames",
   "behind_frames",
   "patch_build_expiry",
   "developer_mode",
   "channel",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[expect(
   clippy::struct_excessive_bools,
   reason = "each one is a line of launcher.conf"
)]
pub struct StarterConfig {
   pub welcomed:           bool,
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

impl Default for StarterConfig {
   fn default() -> Self {
      let (on, off) = (true, false);
      Self {
         welcomed:           off,
         auto_start:         on,
         start_minimized:    off,
         auto_update:        on,
         low_memory:         on,
         front_frames:       0,
         behind_frames:      0,
         patch_build_expiry: on,
         developer_mode:     off,
         channel:            Channel::default(),
      }
   }
}

enum Entry<'a> {
   Switch(&'a mut bool),
   Frames(&'a mut u16),
   Channel(&'a mut Channel),
}

impl Entry<'_> {
   fn read(self, value: &str) {
      match self {
         Self::Switch(on) => *on = value.parse().unwrap_or(*on),
         Self::Frames(most) => {
            let wanted = value.parse().ok();
            *most = wanted.filter(|most| FRAMES.contains(most)).unwrap_or(0);
         },
         Self::Channel(channel) => *channel = Channel::parse(value).unwrap_or_default(),
      }
   }
}

impl Display for Entry<'_> {
   fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
      match self {
         Self::Switch(on) => on.fmt(f),
         Self::Frames(most) => most.fmt(f),
         Self::Channel(channel) => channel.name().fmt(f),
      }
   }
}

impl StarterConfig {
   fn entry(&mut self, key: &str) -> Option<Entry<'_>> {
      Some(match key {
         "onboarded" => Entry::Switch(&mut self.welcomed),
         "auto_start" => Entry::Switch(&mut self.auto_start),
         "start_minimized" => Entry::Switch(&mut self.start_minimized),
         "auto_update" => Entry::Switch(&mut self.auto_update),
         "low_memory" => Entry::Switch(&mut self.low_memory),
         "front_frames" => Entry::Frames(&mut self.front_frames),
         "behind_frames" => Entry::Frames(&mut self.behind_frames),
         "patch_build_expiry" => Entry::Switch(&mut self.patch_build_expiry),
         "developer_mode" => Entry::Switch(&mut self.developer_mode),
         "channel" => Entry::Channel(&mut self.channel),
         _ => return None,
      })
   }

   #[must_use]
   pub fn parse(text: &str) -> Self {
      let mut config = Self::default();
      for (key, value) in text.lines().filter_map(|line| line.split_once('=')) {
         if let Some(entry) = config.entry(key.trim()) {
            entry.read(value.trim());
         }
      }
      config
   }

   #[must_use]
   pub fn render(mut self) -> String {
      let lines = KEYS.map(|key| {
         let entry = self.entry(key);
         entry.map_or_else(String::new, |entry| format!("{key}={entry}\n"))
      });
      lines.concat()
   }

   const fn autostart(self) -> Autostart {
      if !self.auto_start {
         Autostart::Disabled
      } else if self.start_minimized {
         Autostart::Minimized
      } else {
         Autostart::Normal
      }
   }
}

pub fn read(home: &Path) -> io::Result<StarterConfig> {
   match fs::read_to_string(home.join(FILE)) {
      Ok(text) => Ok(StarterConfig::parse(&text)),
      Err(err) if err.kind() == ErrorKind::NotFound => Ok(StarterConfig::default()),
      Err(err) => Err(err),
   }
}

static KEPT: Mutex<Kept> = Mutex::new(Kept {
   config:     None,
   unreadable: false,
});

struct Kept {
   config:     Option<StarterConfig>,
   unreadable: bool,
}

impl Kept {
   fn config(&mut self, home: Option<&Path>) -> StarterConfig {
      match (self.config, home) {
         (Some(config), _) => config,
         (None, None) => StarterConfig::default(),
         (None, Some(home)) => {
            let config = read(home).unwrap_or_else(|err| {
               log::warn!("reading {FILE} failed: {err}");
               self.unreadable = true;
               StarterConfig::default()
            });
            *self.config.insert(config)
         },
      }
   }

   fn change(&mut self, home: Option<&Path>, change: impl FnOnce(&mut StarterConfig)) {
      let mut config = self.config(home);
      change(&mut config);
      self.config = Some(config);
   }
}

fn home() -> Option<PathBuf> {
   phoenix_runtime::state().map(|state| state.home.clone())
}

pub fn load() -> StarterConfig {
   locked(&KEPT).config(home().as_deref())
}

pub fn update(change: impl FnOnce(&mut StarterConfig)) {
   locked(&KEPT).change(home().as_deref(), change);
}

fn save() -> Result<(), String> {
   static TAKE_TURNS: Mutex<()> = Mutex::new(());

   let _saving = locked(&TAKE_TURNS);
   let config = load();
   if locked(&KEPT).unreadable {
      return Err(format!("reading {FILE} failed, so it stays as it is"));
   }
   let file = home()
      .ok_or("Velacord's core isn't running yet")?
      .join(FILE);
   whole_file::replace(&file, config.render().as_bytes())
      .map_err(|err| format!("{}: {err}", file.display()))?;
   let autostart = config.autostart();
   phoenix_ui_desktop::open_with_system(autostart).map_err(|err| err.to_string())
}

pub fn store_channel(channel: Channel) -> Result<(), String> {
   let before = load().channel;
   update(|config| config.channel = channel);
   if let Err(err) = save() {
      update(|config| config.channel = before);
      return Err(err);
   }
   log::info!("the next start uses the {} channel", channel.name());
   Ok(())
}

pub fn store_or_warn() {
   if let Err(err) = save() {
      log::warn!("{FILE}: {err}");
      phoenix_ui_desktop::toast("Couldn't save Velacord's startup settings. Try again.");
   }
}

#[cfg(test)]
mod tests {
   use std::{
      env,
      process,
   };

   use super::*;

   fn usual(change: impl FnOnce(&mut StarterConfig)) -> StarterConfig {
      let mut config = StarterConfig::default();
      change(&mut config);
      config
   }

   #[test]
   fn an_empty_file_means_the_usual_settings() {
      let lines = [
         "onboarded=false\n",
         "auto_start=true\n",
         "start_minimized=false\n",
         "auto_update=true\n",
         "low_memory=true\n",
         "front_frames=0\n",
         "behind_frames=0\n",
         "patch_build_expiry=true\n",
         "developer_mode=false\n",
         "channel=stable\n",
      ];
      assert_eq!(StarterConfig::parse(""), StarterConfig::default());
      assert_eq!(StarterConfig::default().render(), lines.concat());
   }

   #[test]
   fn every_setting_is_read_back() {
      let config = StarterConfig {
         welcomed:           true,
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
      assert_eq!(StarterConfig::parse(&config.render()), config);
   }

   #[test]
   fn lines_that_make_no_sense_change_nothing() {
      let text = "# comment\r\nauto_update = false\r\nonboarded=yes\nother=true\nauto_start\n";
      let config = usual(|config| config.auto_update = false);
      assert_eq!(StarterConfig::parse(text), config);
      let config = usual(|config| config.behind_frames = 30);
      let text = "front_frames=1\nbehind_frames = 30\nchannel=nightly\n";
      assert_eq!(StarterConfig::parse(text), config);
      let config = usual(|config| config.channel = Channel::Prerelease);
      assert_eq!(StarterConfig::parse("channel = prerelease\r\n"), config);
   }

   #[test]
   fn the_start_with_windows_follows_both_switches() {
      let start = |auto_start, start_minimized| {
         let config = StarterConfig {
            auto_start,
            start_minimized,
            ..StarterConfig::default()
         };
         config.autostart()
      };
      assert!(matches!(start(true, false), Autostart::Normal));
      assert!(matches!(start(true, true), Autostart::Minimized));
      assert!(matches!(start(false, true), Autostart::Disabled));
   }

   #[test]
   fn settings_asked_for_too_early_are_read_after_the_start() {
      let home = env::temp_dir().join(format!("velacord-conf-{}", process::id()));
      fs::create_dir_all(&home).unwrap();
      let saved = usual(|config| config.welcomed = true);
      fs::write(home.join(FILE), saved.render()).unwrap();
      let mut kept = Kept {
         config:     None,
         unreadable: false,
      };
      assert_eq!(kept.config(None), StarterConfig::default());
      assert_eq!(kept.config(Some(&home)), saved);
      kept.change(None, |config| config.low_memory = false);
      let changed = kept.config(Some(&home));
      assert!(changed.welcomed && !changed.low_memory);

      fs::remove_file(home.join(FILE)).unwrap();
      assert_eq!(read(&home).unwrap(), StarterConfig::default());
      fs::create_dir(home.join(FILE)).unwrap();
      let mut kept = Kept {
         config:     None,
         unreadable: false,
      };
      assert_eq!(kept.config(Some(&home)), StarterConfig::default());
      assert!(kept.unreadable);
      fs::remove_dir_all(home).unwrap();
   }
}
