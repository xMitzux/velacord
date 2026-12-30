#[cfg(any(windows, target_os = "linux"))] use std::env;
use std::{
   cmp::Ordering,
   fs,
   path::PathBuf,
   time::Duration,
};

use phoenix_runtime::update::Channel;

#[cfg(any(windows, target_os = "linux"))]
use crate::own_discord::{
   self,
   DiscordRelease,
};
use crate::{
   build_guard,
   notices::{
      self,
      Notice,
      NoticeButton,
   },
   tested_builds::{
      self,
      PinnedBuild,
      parts,
   },
};

const YELLOW: u32 = 0xFFF0_B232;
const WINDOW_TIME: Duration = Duration::from_mins(1);
const HIDDEN: &str = "discord-build-notice.dismissed";

pub fn check() {
   #[cfg(target_os = "linux")]
   appimage::remember();
   if build_guard::runs_prerelease() {
      build_guard::look_at_start();
      return;
   }
   #[cfg(any(windows, target_os = "linux"))]
   if own_discord::propose_at_start() {
      return;
   }
   let Some(installed) = installed() else {
      log::info!("Discord's version can't be read");
      return;
   };
   match Untested::find(installed) {
      Ok(Some(untested)) => untested.tell(),
      Ok(None) => {},
      Err(err) => log::info!("looking at Discord's version: {err}"),
   }
}

struct Untested {
   installed:  String,
   supported:  String,
   order:      Option<Ordering>,
   prerelease: bool,
   pin:        Option<PinnedBuild>,
}

impl Untested {
   fn find(installed: String) -> Result<Option<Self>, String> {
      let pins = tested_builds::last().map_or_else(tested_builds::fetch, Ok)?;
      if pins.was_tested(&installed) {
         return Ok(None);
      }
      let Some(supported) = pins.tested().first().map(ToString::to_string) else {
         return Ok(None);
      };
      let order = compare(&installed, &supported);
      let runs_prerelease = || tested_builds::load_pins_for(Channel::Prerelease);
      Ok(Some(Self {
         prerelease: order == Some(Ordering::Greater)
            && runs_prerelease().is_ok_and(|pins| pins.was_tested(&installed)),
         pin: pins.pin.filter(|_| installable(order)),
         installed,
         supported,
         order,
      }))
   }

   const fn title(&self) -> &'static str {
      match self.order {
         Some(Ordering::Greater) if self.prerelease => {
            "Velacord Stable doesn't know this new Discord yet"
         },
         Some(Ordering::Greater) => "Velacord doesn't know this new Discord yet",
         Some(Ordering::Less) => "This Discord is too old for Velacord",
         Some(Ordering::Equal) | None => "Velacord doesn't know this Discord",
      }
   }

   fn advice(&self) -> String {
      let pin = self.pin.as_ref().map(|pin| &pin.version);
      match (self.order, pin) {
         (Some(Ordering::Greater), Some(tested)) if self.prerelease => {
            format!(
               "Velacord Prerelease was tried with it. Go there, or stay on Stable with Discord \
                {tested}."
            )
         },
         (Some(Ordering::Greater), None) if self.prerelease => {
            "Velacord Prerelease was tried with it. Go there and every feature stays on.".to_owned()
         },
         (Some(Ordering::Greater), Some(tested)) => {
            format!(
               "A few features might not work. Discord {tested} is the build Velacord was tried \
                with."
            )
         },
         (Some(Ordering::Greater), None) => "A few features might not work here.".to_owned(),
         (Some(Ordering::Less), Some(tested)) => format!("Discord {tested} is the one to install."),
         (Some(Ordering::Less), None) => "Update Discord.".to_owned(),
         (Some(Ordering::Equal) | None, _) => "A few features might not work.".to_owned(),
      }
   }

   fn body(&self) -> String {
      let (installed, supported) = (&self.installed, &self.supported);
      let advice = self.advice();
      format!("You have {installed}, Velacord was tried with {supported}. {advice}")
   }

   fn buttons(self) -> Vec<NoticeButton> {
      let mut buttons = Vec::new();
      if self.prerelease {
         let switch = build_guard::go_to_prerelease;
         buttons.push(NoticeButton::new("Use Prerelease", true, switch));
      }
      #[cfg(any(windows, target_os = "linux"))]
      if let Some(pin) = self.pin {
         let label = format!("Install {}", pin.version);
         let install = move || install(pin.clone());
         buttons.push(NoticeButton::new(&label, !self.prerelease, install));
      }
      let hide = move || hide(&self.supported);
      buttons.push(NoticeButton::new("Don't show again", false, hide));
      buttons
   }

   fn tell(self) {
      let (installed, supported) = (&self.installed, &self.supported);
      log::warn!("discord version: {installed} here, {supported} tried");
      if is_hidden(supported) {
         return;
      }
      let (title, body) = (self.title(), self.body());
      let notice = Notice {
         accent: Some(YELLOW),
         stays_for: None,
         actions: self.buttons(),
         ..Notice::plain("Velacord", title, Some(&body))
      };
      if notices::show_once_possible(notice, WINDOW_TIME).is_none() {
         phoenix_ui_desktop::notify(title, Some(&body));
      }
   }
}

fn compare(installed: &str, supported: &str) -> Option<Ordering> {
   Some(parts(installed)?.cmp(&parts(supported)?))
}

#[cfg(windows)]
fn installable(order: Option<Ordering>) -> bool {
   order == Some(Ordering::Less)
      && own_discord::is_loadable()
      && (own_discord::install_for_channel() || own_discord::replaceable())
}

#[cfg(target_os = "linux")]
fn installable(_: Option<Ordering>) -> bool {
   own_discord::is_loadable()
}

#[cfg(target_os = "macos")]
const fn installable(_: Option<Ordering>) -> bool {
   false
}

#[cfg(any(windows, target_os = "linux"))]
fn install(pin: PinnedBuild) {
   crate::restart_question::follow();
   #[cfg(windows)]
   let new_discord = DiscordRelease::pinned(pin, None);
   #[cfg(target_os = "linux")]
   let new_discord = DiscordRelease::replacing(pin);
   if !own_discord::download_release(new_discord) {
      phoenix_ui_desktop::toast("Discord is already being downloaded.");
   }
}

fn hidden() -> Option<PathBuf> {
   Some(phoenix_runtime::state()?.home.join(HIDDEN))
}

fn is_hidden(supported: &str) -> bool {
   let hidden = hidden().and_then(|file| fs::read_to_string(file).ok());
   hidden.is_some_and(|version| version.trim() == supported)
}

fn hide(supported: &str) {
   if let Some(Err(err)) = hidden().map(|file| fs::write(file, supported)) {
      log::info!("trouble with the Discord version, {HIDDEN}: {err}");
   }
}

#[cfg(windows)]
pub fn installed() -> Option<String> {
   let version = crate::version_info::of(&env::current_exe().ok()?)?;
   Some(crate::version_info::display(&version))
}

#[cfg(target_os = "linux")]
pub fn installed() -> Option<String> {
   let told = || env::var("VELACORD_DISCORD_VERSION").ok();
   appimage::version()
      .or_else(own_discord::version_in_place)
      .or_else(|| told().filter(|version| !version.is_empty()))
}

#[cfg(target_os = "macos")]
pub fn installed() -> Option<String> {
   use std::process::Command;

   let exe = std::env::current_exe().ok()?;
   let info = exe.parent()?.with_file_name("Info.plist");
   let mut plutil = Command::new("/usr/bin/plutil");
   let read = plutil.args(["-convert", "json", "-o", "-", "--"]).arg(info);
   let read = read.output().ok().filter(|read| read.status.success())?;
   bundle_version(&read.stdout)
}

#[cfg(any(target_os = "macos", test))]
fn bundle_version(info: &[u8]) -> Option<String> {
   #[derive(serde::Deserialize)]
   struct Info {
      #[serde(rename = "CFBundleShortVersionString")]
      short: String,
      #[serde(rename = "CFBundleVersion")]
      full:  String,
   }

   let Info { short, full } = serde_json::from_slice(info).ok()?;
   Some(if full.contains('.') {
      full
   } else {
      format!("{short}.{full}")
   })
}

#[cfg(target_os = "linux")]
mod appimage {
   use std::{
      env,
      fs,
      io,
      path::Path,
      time::UNIX_EPOCH,
   };

   const RECORD: &str = "discord-build";

   pub fn version() -> Option<String> {
      let files = fs::read_dir(env::var_os("APPDIR")?).ok()?;
      let mut entries = files
         .flatten()
         .map(|file| file.path())
         .filter(|file| file.extension().is_some_and(|ending| ending == "desktop"))
         .filter_map(|file| fs::read_to_string(file).ok());
      entries.find_map(|entry| super::entry_version(&entry))
   }

   pub fn remember() {
      let (Some(image), Some(state)) = (env::var_os("APPIMAGE"), phoenix_runtime::state()) else {
         return;
      };
      let (Some(version), Ok(stamp)) = (version(), stamp(Path::new(&image))) else {
         return;
      };
      let record = state.home.join(RECORD);
      let line = format!("{stamp} {version}\n");
      if fs::read_to_string(&record).is_ok_and(|before| before == line) {
         return;
      }
      if let Err(err) = fs::write(&record, line) {
         log::info!(
            "trouble with the Discord version, {}: {err}",
            record.display()
         );
      }
   }

   fn stamp(image: &Path) -> io::Result<String> {
      let about = fs::metadata(image)?;
      let changed = about.modified()?.duration_since(UNIX_EPOCH);
      let changed = changed.map_err(io::Error::other)?.as_secs();
      Ok(format!("{}-{changed}", about.len()))
   }
}

#[cfg(any(target_os = "linux", test))]
fn entry_version(entry: &str) -> Option<String> {
   let version = entry
      .lines()
      .find_map(|line| line.strip_prefix("X-AppImage-Version="))?;
   Some(version.trim().to_owned())
}

#[cfg(test)]
mod tests {
   use super::*;

   const TESTED: &str = "2.0.100825";

   fn untested(installed: &str, prerelease: bool, installable: bool) -> Untested {
      Untested {
         installed: installed.to_owned(),
         supported: TESTED.to_owned(),
         order: compare(installed, TESTED),
         prerelease,
         pin: installable.then(|| {
            PinnedBuild {
               version:  TESTED.to_owned(),
               url:      String::new(),
               sha256:   String::new(),
               size:     1,
               previous: None,
            }
         }),
      }
   }

   #[test]
   fn versions_are_compared_number_by_number() {
      for (installed, supported, order) in [
         ("0.1.0.2229", "0.1.0.2334", Some(Ordering::Less)),
         ("0.1.0.2334", "0.1.0.2334", Some(Ordering::Equal)),
         ("0.1.1.0", "0.1.0.2334", Some(Ordering::Greater)),
         ("2.0.131072", TESTED, Some(Ordering::Greater)),
         ("0.1.0-dev", "0.1.0.2334", None),
      ] {
         assert_eq!(compare(installed, supported), order, "{installed}");
      }
   }

   #[test]
   fn the_notice_says_what_to_do() {
      let newer = "2.0.131072";
      let older = "0.1.0.2498";
      for (installed, prerelease, installable, title, advice) in [
         (
            newer,
            true,
            true,
            "Velacord Stable doesn't know this new Discord yet",
            "Velacord Prerelease was tried with it. Go there, or stay on Stable with Discord \
             2.0.100825.",
         ),
         (
            newer,
            true,
            false,
            "Velacord Stable doesn't know this new Discord yet",
            "Velacord Prerelease was tried with it. Go there and every feature stays on.",
         ),
         (
            newer,
            false,
            true,
            "Velacord doesn't know this new Discord yet",
            "A few features might not work. Discord 2.0.100825 is the build Velacord was tried \
             with.",
         ),
         (
            newer,
            false,
            false,
            "Velacord doesn't know this new Discord yet",
            "A few features might not work here.",
         ),
         (
            older,
            false,
            true,
            "This Discord is too old for Velacord",
            "Discord 2.0.100825 is the one to install.",
         ),
         (
            older,
            false,
            false,
            "This Discord is too old for Velacord",
            "Update Discord.",
         ),
         (
            "dev",
            false,
            true,
            "Velacord doesn't know this Discord",
            "A few features might not work.",
         ),
      ] {
         let untested = untested(installed, prerelease, installable);
         assert_eq!(
            (untested.title(), untested.advice().as_str()),
            (title, advice)
         );
         let start = format!("You have {installed}, Velacord was tried with {TESTED}. ");
         assert_eq!(untested.body(), start + advice);
      }
   }

   #[test]
   fn the_buttons_fit_the_advice() {
      let labels = |untested: Untested| {
         let buttons = untested.buttons();
         Vec::from_iter(buttons.iter().map(|button| button.label.clone()))
      };
      let hide = "Don't show again";
      assert_eq!(labels(untested("3.0", false, false)), [hide]);
      assert_eq!(labels(untested("3.0", true, false)), [
         "Use Prerelease",
         hide
      ]);
      #[cfg(any(windows, target_os = "linux"))]
      assert_eq!(labels(untested("3.0", true, true)), [
         "Use Prerelease",
         "Install 2.0.100825",
         hide
      ]);
   }

   #[test]
   fn other_systems_write_the_version_down_themselves() {
      let info = |full: &str| {
         let text = format!(
            r#"{{ "CFBundleShortVersionString": "0.1.0", "CFBundleVersion": "{full}", "a": 1 }}"#
         );
         bundle_version(text.as_bytes())
      };
      assert_eq!(info("2498").as_deref(), Some("0.1.0.2498"));
      assert_eq!(info("2.0.100825").as_deref(), Some("2.0.100825"));
      assert_eq!(bundle_version(b"{}"), None);
      let entry = "[Desktop Entry]\nName=Discord\nX-AppImage-Version= 0.1.0.2498 \n";
      assert_eq!(entry_version(entry).as_deref(), Some("0.1.0.2498"));
      assert_eq!(entry_version("Version=1"), None);
   }
}
