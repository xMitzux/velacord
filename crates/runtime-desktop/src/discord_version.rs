use std::{
   cmp::Ordering,
   time::Duration,
};

use phoenix_runtime::update::Channel;

use crate::{
   discord_pins,
   notices::{
      self,
      Notice,
      NoticeAction,
   },
};

const WARNING: u32 = 0xFFF0_B232;

pub fn check() {
   #[cfg(target_os = "linux")]
   record_appimage();
   if crate::channel_gate::on_prerelease() {
      crate::channel_gate::check_on_start();
      return;
   }
   #[cfg(any(windows, target_os = "linux"))]
   if crate::discord_update::offer_on_start() {
      return;
   }
   let Some(installed) = installed() else {
      log::info!("discord version: cannot read this Discord's version");
      return;
   };
   let pins = match discord_pins::last().map_or_else(discord_pins::fetch, Ok) {
      Ok(pins) => pins,
      Err(err) => {
         log::info!("discord version check: {err}");
         return;
      },
   };
   if pins.is_tested(&installed) {
      return;
   }
   let Some(supported) = pins.tested().first().map(|&version| version.to_owned()) else {
      return;
   };
   let order = compare(&installed, &supported);
   #[cfg(windows)]
   let installable = pins.pin.filter(|_| {
      order == Some(Ordering::Less)
         && crate::discord_update::can_download()
         && (crate::discord_update::channel_install() || crate::discord_update::replaceable())
   });
   #[cfg(target_os = "linux")]
   let installable = pins.pin.filter(|_| crate::discord_update::can_download());
   #[cfg(not(any(windows, target_os = "linux")))]
   let installable: Option<discord_pins::Pin> = None;
   let prerelease = order == Some(Ordering::Greater)
      && discord_pins::fetch_for(Channel::Prerelease).is_ok_and(|pins| pins.is_tested(&installed));
   let (title, advice) = wording(order, prerelease, installable.is_some(), &supported);
   log::warn!("discord version: running {installed}, supported {supported}");
   if dismissed(&supported) {
      return;
   }
   let body = format!("Running {installed}, Velacord is tested with {supported}. {advice}");
   let actions = actions(prerelease, installable.as_ref(), supported);
   let notice = Notice {
      source: "Velacord".to_owned(),
      title: title.to_owned(),
      body: Some(body.clone()),
      accent: Some(WARNING),
      duration: None,
      pressable: false,
      picture: None,
      actions,
   };
   if notices::show_when_ready(notice, Duration::from_secs(60)).is_none() {
      phoenix_ui_desktop::notify(title, Some(&body));
   }
}

fn wording(
   order: Option<Ordering>,
   prerelease: bool,
   installable: bool,
   supported: &str,
) -> (&'static str, String) {
   match order {
      Some(Ordering::Greater) if prerelease => {
         (
            "Discord is newer than Velacord Stable supports",
            if installable {
               format!(
                  "Velacord Prerelease is tested with this build. Switch to it, or install \
                   Discord {supported} to stay on Stable."
               )
            } else {
               "Velacord Prerelease is tested with this build. Switch to it to keep every \
                feature on."
                  .to_owned()
            },
         )
      },
      Some(Ordering::Less) => {
         (
            "Discord is older than Velacord supports",
            if installable {
               format!("Install Discord {supported} to update it.")
            } else {
               "Update Discord.".to_owned()
            },
         )
      },
      Some(Ordering::Greater) => {
         (
            "Discord is newer than Velacord supports",
            if installable {
               format!(
                  "Some features may not work on this build. Install Discord {supported} to go \
                   back to the tested one."
               )
            } else {
               "Some features may not work on this build.".to_owned()
            },
         )
      },
      Some(Ordering::Equal) | None => {
         (
            "Discord is not a build Velacord supports",
            "Some features may not work.".to_owned(),
         )
      },
   }
}

fn actions(
   prerelease: bool,
   installable: Option<&discord_pins::Pin>,
   supported: String,
) -> Vec<NoticeAction> {
   let mut actions = Vec::new();
   if prerelease {
      actions.push(NoticeAction::new(
         "Switch to Prerelease",
         true,
         crate::channel_gate::switch_to_prerelease,
      ));
   }
   #[cfg(any(windows, target_os = "linux"))]
   if let Some(pin) = installable.cloned() {
      let label = format!("Install {}", pin.version);
      actions.push(NoticeAction::new(&label, !prerelease, move || install(pin.clone())));
   }
   #[cfg(not(any(windows, target_os = "linux")))]
   let _ = installable;
   actions.push(NoticeAction::new("Don't show again", false, move || {
      dismiss(&supported);
   }));
   actions
}

const DISMISSED: &str = "discord-build-notice.dismissed";

fn dismissed(supported: &str) -> bool {
   phoenix_runtime::state().is_some_and(|state| {
      std::fs::read_to_string(state.home.join(DISMISSED)).is_ok_and(|text| text.trim() == supported)
   })
}

fn dismiss(supported: &str) {
   if let Some(state) = phoenix_runtime::state()
      && let Err(err) = std::fs::write(state.home.join(DISMISSED), supported)
   {
      log::info!("discord version: {DISMISSED}: {err}");
   }
}

#[cfg(any(windows, target_os = "linux"))]
fn install(pin: discord_pins::Pin) {
   use crate::discord_update;
   crate::discord_prompt::follow();
   #[cfg(windows)]
   let distro = discord_update::Distro::pinned(pin, None);
   #[cfg(target_os = "linux")]
   let distro = discord_update::Distro::replacing(pin);
   if !discord_update::download_distro(distro) {
      phoenix_ui_desktop::toast("A Discord download is already running.");
   }
}

#[cfg(target_os = "linux")]
fn record_appimage() {
   use std::time::UNIX_EPOCH;

   let Some(image) = std::env::var_os("APPIMAGE") else {
      return;
   };
   let (Some(build), Some(state)) = (appimage_version(), phoenix_runtime::state()) else {
      return;
   };
   let Some(stamp) = std::fs::metadata(&image).ok().and_then(|meta| {
      let modified = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
      Some(format!("{}-{}", meta.len(), modified.as_secs()))
   }) else {
      return;
   };
   let line = format!("{stamp} {build}\n");
   let path = state.home.join("discord-build");
   if std::fs::read_to_string(&path).ok().as_deref() != Some(line.as_str())
      && let Err(err) = std::fs::write(&path, line)
   {
      log::info!("discord version: {}: {err}", path.display());
   }
}

fn compare(installed: &str, supported: &str) -> Option<Ordering> {
   let parts = |version: &str| {
      version
         .split('.')
         .map(|part| part.parse::<u32>().ok())
         .collect::<Option<Vec<_>>>()
   };
   Some(parts(installed)?.cmp(&parts(supported)?))
}

#[cfg(target_os = "linux")]
pub fn installed() -> Option<String> {
   appimage_version()
      .or_else(crate::discord_update::managed_version)
      .or_else(|| {
         std::env::var("VELACORD_DISCORD_VERSION")
            .ok()
            .filter(|version| !version.is_empty())
      })
}

#[cfg(target_os = "linux")]
fn appimage_version() -> Option<String> {
   let dir = std::env::var_os("APPDIR")?;
   std::fs::read_dir(dir)
      .ok()?
      .flatten()
      .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "desktop"))
      .find_map(|entry| {
         std::fs::read_to_string(entry.path())
            .ok()?
            .lines()
            .find_map(|line| {
               line
                  .strip_prefix("X-AppImage-Version=")
                  .map(|version| version.trim().to_owned())
            })
      })
}

#[cfg(windows)]
pub fn installed() -> Option<String> {
   let exe = std::env::current_exe().ok()?;
   crate::version_info::of(&exe).map(|version| crate::version_info::display(&version))
}

#[cfg(target_os = "macos")]
pub fn installed() -> Option<String> {
   #[derive(serde::Deserialize)]
   struct Bundle {
      #[serde(rename = "CFBundleShortVersionString")]
      release: String,
      #[serde(rename = "CFBundleVersion")]
      build:   String,
   }

   let exe = std::env::current_exe().ok()?;
   let plist = exe.parent()?.parent()?.join("Info.plist");
   let output = std::process::Command::new("/usr/bin/plutil")
      .args(["-convert", "json", "-o", "-", "--"])
      .arg(plist)
      .output()
      .ok()?;
   if !output.status.success() {
      return None;
   }
   let bundle: Bundle = serde_json::from_slice(&output.stdout).ok()?;
   Some(if bundle.build.contains('.') {
      bundle.build
   } else {
      format!("{}.{}", bundle.release, bundle.build)
   })
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn orders_versions() {
      assert_eq!(compare("0.1.0.2229", "0.1.0.2334"), Some(Ordering::Less));
      assert_eq!(compare("0.1.0.2334", "0.1.0.2334"), Some(Ordering::Equal));
      assert_eq!(compare("0.1.1.0", "0.1.0.2334"), Some(Ordering::Greater));
      assert_eq!(compare("2.0.100825", "0.1.0.2498"), Some(Ordering::Greater));
      assert_eq!(compare("2.0.131072", "2.0.100825"), Some(Ordering::Greater));
      assert_eq!(compare("0.1.0-dev", "0.1.0.2334"), None);
   }
}
