use std::sync::{
   Arc,
   OnceLock,
};

use phoenix_runtime::update::{
   self,
   Channel,
   Update,
};

use super::{
   RELEASE,
   actions::{
      OnTurn,
      click,
      click_apart,
   },
   chrome::{
      Button,
      Card,
      Ui,
   },
   commands,
   raw::RawDiv,
   words,
};
use crate::{
   channel_gate::{
      self,
      Gate,
   },
   config::{
      self,
      LauncherConfig,
   },
   health,
   modal::{
      self,
      ModalButton,
      ModalSection,
      PageModalSpec,
   },
   recovery,
   safe_mode,
   settings,
};

#[cfg(any(windows, target_os = "linux"))] mod discord;
#[cfg(windows)] mod frames;
#[cfg(target_os = "macos")] mod pinned;

#[cfg(target_os = "macos")] use pinned as discord;

const fn card(gap: f32) -> Card {
   Card {
      gap,
      pad: 16.0,
      round: 8.0,
      line: 0.20,
   }
}

fn divided(ui: &Ui, card: &Card, rows: impl IntoIterator<Item = RawDiv>) -> RawDiv {
   let mut rows = rows.into_iter();
   let card = ui.card(card).with_all(rows.next());
   rows.fold(card, |card, row| card.with(ui.divider()).with(row))
}

pub(super) fn draw(ui: &Ui, root: RawDiv) -> RawDiv {
   let troubles = if insider() {
      "Developer"
   } else {
      "Troubleshooting"
   };
   let sections = [
      (troubles, developer(ui)),
      ("Startup", startup(ui)),
      #[cfg(windows)]
      ("Performance", frames::performance(ui)),
      ("Uninstall", uninstall(ui)),
   ];
   sections.into_iter().fold(root, |root, (title, rows)| {
      root
         .with_all(ui.title(title, ui.colors.muted, 13.0))
         .with(divided(ui, &card(12.0), rows))
   })
}

fn insider() -> bool {
   let on_the_team = || {
      let state = phoenix_runtime::state();
      state.is_some_and(|state| state.home.join("team-access").is_file())
   };
   std::env::var_os("VELACORD_DEVTOOLS").is_some() || on_the_team()
}

fn change_config(change: impl FnOnce(&mut LauncherConfig)) {
   config::update(change);
   std::thread::spawn(config::save_or_report);
   settings::refresh();
}

fn setting(set: fn(&mut LauncherConfig, bool)) -> OnTurn {
   Arc::new(move |on| change_config(|config| set(config, on)))
}

fn developer(ui: &Ui) -> Vec<RawDiv> {
   let mut rows = Vec::new();
   if insider() {
      rows.push(ui.switch(
         "velacord-staff-unlock",
         "Staff Unlock",
         Some("Unlock Discord staff-only settings, experiments, and internal developer menus."),
         phoenix_runtime::staff_enabled(),
         Arc::new(phoenix_runtime::set_staff_enabled),
      ));
      rows.push(ui.switch(
         "velacord-developer-mode",
         "Developer Mode",
         Some(
            "Unlock unsupported options such as installing any Windows Discord build from \
             manifests. You will not receive support while this is enabled.",
         ),
         config::load().developer_mode,
         Arc::new(turn_developer_mode),
      ));
      let about = format!(
         "See live logs, network requests and plugins ({}).",
         phoenix_ui_desktop::DEVTOOLS_SHORTCUT
      );
      let open = click(phoenix_ui_desktop::open_devtools);
      rows.push(ui.action_row(
         "Runtime Console & DevTools",
         &about,
         Button::medium("velacord-open-devtools", "Open DevTools", open),
      ));
   }
   rows.push(safe_mode_row(ui));
   rows
}

fn turn_developer_mode(on: bool) {
   if on {
      confirm_developer_mode();
      settings::refresh();
   } else {
      change_config(|config| config.developer_mode = false);
      log::info!("velacord developer mode disabled");
   }
}

fn safe_mode_row(ui: &Ui) -> RawDiv {
   let about = if safe_mode::features_off() {
      "Discord crashed twice in a row, so Velacord is paused. It turns back on by itself with its \
       next update. Restart to try it now."
   } else if safe_mode::reason().is_some() {
      "Plugins are off for this start. Restart to load them again."
   } else {
      "Restart Discord with every plugin off for one start, to find one that crashes or freezes \
       it. Your plugin choices are kept."
   };
   let (label, run) = if safe_mode::reason().is_some() {
      ("Restart Normally", click(commands::restart_velacord))
   } else {
      (
         "Restart Without Plugins",
         click_apart(safe_mode::restart_without_plugins),
      )
   };
   let button = Button::medium("velacord-safe-mode", label, run);
   ui.action_row("Safe Mode", about, button)
}

fn uninstall(ui: &Ui) -> Vec<RawDiv> {
   let ask = click_apart(crate::removal::ask);
   vec![ui.action_row(
      "Uninstall Velacord",
      "Remove Velacord from this computer. Discord and your login stay. You are asked first, and \
       you choose if your settings are deleted too.",
      Button::medium("velacord-uninstall", "Uninstall", ask).critical(),
   )]
}

fn startup(ui: &Ui) -> Vec<RawDiv> {
   let config = config::load();
   let mut rows = vec![ui.switch(
      "velacord-auto-start",
      "Start Velacord on login",
      Some("Open Discord with Velacord when you sign in to your computer."),
      config.auto_start,
      setting(|config, on| config.auto_start = on),
   )];
   #[cfg(windows)]
   rows.push(ui.switch(
      "velacord-start-minimized",
      "Start minimized on login",
      Some("Open Discord in the system tray when Velacord starts at Windows sign-in."),
      config.start_minimized,
      setting(|config, on| config.start_minimized = on),
   ));
   rows.push(ui.switch(
      "velacord-auto-update",
      "Auto-update Velacord",
      Some(
         "Gets the newest Velacord when the launcher starts Discord. Plugins update on their own, \
          checked every hour. If an update wants more access, it asks you first.",
      ),
      config.auto_update,
      setting(|config, on| config.auto_update = on),
   ));
   rows.extend(missing_extras(ui));
   rows
}

fn missing_extras(ui: &Ui) -> Option<RawDiv> {
   let missing = health::snapshot().feature_failures();
   if missing.is_empty() {
      return None;
   }
   let names: Vec<_> = missing.iter().map(|patch| patch.name).collect();
   let names = health::friendly_list(&names);
   let about = format!(
      "A few extras are not available in this Discord version yet: {names}. Everything else \
       works, and they come back on their own once Velacord supports this version."
   );
   Some(ui.kit.text_block("Discord version check", &about))
}

fn confirm_developer_mode() {
   let page = Arc::new(OnceLock::new());
   let shown = Arc::clone(&page);
   let turn_on = move || {
      if let Some(shown) = shown.get() {
         modal::close_page(*shown);
      }
      change_config(|config| config.developer_mode = true);
      log::warn!("velacord developer mode enabled");
   };
   let about = "Developer Mode unlocks unsupported tools such as installing unverified or older \
                Discord builds from manifests. Builds installed this way can break Velacord \
                patches or crash Discord.\n\nYou will not receive support while Developer Mode is \
                enabled.";
   let id = modal::open_page(PageModalSpec {
      title:    "Enable Velacord Developer Mode?".to_owned(),
      sections: vec![
         ModalSection::Text {
            title: Some("No support while enabled".to_owned()),
            text:  about.to_owned(),
         },
         ModalSection::Footer(vec![ModalButton {
            label:    "Enable Developer Mode".to_owned(),
            danger:   true,
            primary:  false,
            on_press: Arc::new(turn_on),
         }]),
      ],
   });
   page.get_or_init(|| id);
}

pub(super) fn updates(ui: &Ui) -> RawDiv {
   let Offer { text, step } = Offer::now();
   let mut rows = vec![
      ui.action_row("Velacord Updates", &text, step.button()),
      channel(ui),
   ];
   rows.extend(discord::rows(ui));
   let join = click(commands::open_invite);
   rows.push(ui.action_row(
      "Velacord Discord Server",
      "Get help, report bugs, and follow new releases.",
      Button::medium("velacord-join-server", "Join Server", join),
   ));
   divided(ui, &card(10.0), rows)
}

fn channel(ui: &Ui) -> RawDiv {
   let (chosen, active) = (config::load().channel, update::channel());
   let gate = channel_gate::gate();
   let about = match (&gate, chosen, active) {
      (Gate::Checking, ..) => "Checking which Discord build Prerelease needs...".to_owned(),
      (_, Channel::Stable, Channel::Stable) => {
         "Get Velacord builds from the prerelease branch before they reach a release. They can \
          break: if one won't start, run Velacord's installer or launcher with --channel stable."
            .to_owned()
      },
      (_, Channel::Prerelease, Channel::Prerelease) => {
         let build = update::VERSION;
         format!("On the prerelease channel (build {build}). Turn this off to go back to Stable.")
      },
      _ => {
         let (now, then) = (active.label(), chosen.label());
         format!("On {now} until Discord restarts, then {then}.")
      },
   };
   let ask = |on| {
      channel_gate::request(if on {
         Channel::Prerelease
      } else {
         Channel::Stable
      });
      settings::refresh();
   };
   let stack = ui
      .stack(8.0)
      .with(ui.switch(
         "velacord-prerelease",
         "Prerelease Channel",
         Some(&about),
         chosen == Channel::Prerelease,
         Arc::new(ask),
      ))
      .with_all(gate_rows(ui, &gate));
   if chosen == active {
      return stack;
   }
   let restart = discord::restart().unwrap_or_else(|| click(commands::restart_velacord));
   let about = format!(
      "The launcher fetches Velacord from {} when it starts Discord again.",
      chosen.label()
   );
   let button = Button::medium("velacord-channel-restart", "Restart Discord", restart);
   stack.with(ui.action_row("Restart Needed", &about, button.primary()))
}

fn gate_rows(ui: &Ui, gate: &Gate) -> Vec<RawDiv> {
   let cancel = |id| Button::medium(id, "Cancel", click(channel_gate::cancel));
   match gate {
      Gate::Offer(pin) => {
         let (title, about) = channel_gate::offer_text(pin);
         let download = click(channel_gate::download);
         let buttons = [
            Button::medium("velacord-channel-download", "Download", download).primary(),
            cancel("velacord-channel-cancel"),
         ];
         vec![
            ui.kit.text_block(&title, &about),
            ui.buttons(ui.row(8.0), buttons),
         ]
      },
      #[cfg(any(windows, target_os = "linux"))]
      Gate::Staging(pin) => {
         let title = format!("Downloading Discord {} for Prerelease", pin.version);
         let (about, done) = discord::progress();
         vec![
            ui.action_row(&title, &about, cancel("velacord-channel-staging")),
            ui.progress_bar(done),
         ]
      },
      Gate::Refused(why) => vec![ui.kit.text_block("Channel not switched", why)],
      Gate::Note(note) => vec![ui.kit.text_block("Discord", note)],
      _ => Vec::new(),
   }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
   Wait,
   Check,
   Apply,
   Restart,
}

impl Step {
   fn button(self) -> Button<'static> {
      let (label, run) = match self {
         Self::Wait => ("Working...", click(update::check_now)),
         Self::Check => ("Check for Updates", click(update::check_now)),
         Self::Apply => ("Apply Updates", click(update::apply)),
         Self::Restart => ("Restart Velacord", click(commands::restart_velacord)),
      };
      Button::medium("velacord-updates", label, run)
         .primary_if(matches!(self, Self::Apply | Self::Restart))
   }
}

struct Offer {
   text: String,
   step: Step,
}

impl Offer {
   const fn new(text: String, step: Step) -> Self {
      Self { text, step }
   }

   fn now() -> Self {
      let status = update::status().map(friendly);
      if update::busy() {
         let text = status.unwrap_or_else(|| "Checking for updates...".to_owned());
         return Self::new(text, Step::Wait);
      }
      match update::found() {
         Some(_) if update::test_build() => {
            let text = "This is a test build, so updates are off. Local plugins stay as they are.";
            Self::new(text.to_owned(), Step::Check)
         },
         Some(found) => Self::of(&found, status.as_deref()).unwrap_or_else(|| Self::none(status)),
         None => Self::none(status),
      }
   }

   fn none(status: Option<String>) -> Self {
      let build = update::VERSION;
      let released = || format!("Velacord {RELEASE} is up to date (build {build}).");
      let noted = |note| format!("{note}. Velacord {RELEASE} (build {build}).");
      let text = status.unwrap_or_else(|| development_note().map_or_else(released, noted));
      Self::new(text, Step::Check)
   }

   fn of(found: &Update, status: Option<&str>) -> Option<Self> {
      let version = found.loader.as_deref();
      let or_status = |text: String| status.map_or(text, str::to_owned);
      if let Some(version) = version {
         if crate::update_is_staged(found) {
            let text = format!("Velacord {version} is ready. Restart to apply it.");
            return Some(Self::new(text, Step::Restart));
         }
         let kept = crate::managed::kept(version);
         if let Some(why) = kept.filter(|_| !crate::loader_is_installed(version)) {
            let why = why.describe();
            let text =
               format!("Velacord {version} was installed, but the restart did not load it: {why}.");
            return Some(Self::new(or_status(text), Step::Apply));
         }
      }
      if !found.plugins.is_empty() {
         let ready = format!("Updates ready for {}", crate::plugin_count(&found.plugins));
         let more = version
            .map(|version| format!("Velacord {version} available{}", hint(version)))
            .or_else(development_note);
         let text = more.map_or_else(|| ready.clone(), |more| format!("{ready} · {more}"));
         return Some(Self::new(text, Step::Apply));
      }
      let version = version?;
      Some(if recovery::installs_loader() {
         let text = format!("Velacord {version} is available.");
         Self::new(or_status(text), Step::Apply)
      } else {
         let text = format!("Velacord {version} is available — restart Velacord to update.");
         Self::new(text, Step::Check)
      })
   }
}

fn hint(version: &str) -> &'static str {
   if crate::loader_is_installed(version) {
      " (restart to apply)"
   } else if recovery::installs_loader() {
      ""
   } else {
      " (restart to update)"
   }
}

fn development_note() -> Option<String> {
   crate::managed::loader().updates().development_note()
}

fn friendly(status: String) -> String {
   let Some((what, reason)) = status.split_once(" failed: ") else {
      return status;
   };
   if what == "Update check" {
      let hint = "Check your internet connection and try again.";
      return words::with_reason("Couldn't check for updates", reason, hint);
   }
   words::with_reason(&format!("{what} didn't work"), reason, "Try again later.")
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn a_failed_check_is_told_in_plain_words() {
      let told = friendly("Update check failed: no route".to_owned());
      assert!(told.starts_with("Couldn't check for updates"), "{told}");
      let told = friendly("Installing failed: disk full".to_owned());
      assert!(told.starts_with("Installing didn't work"), "{told}");
      assert_eq!(friendly("All good".to_owned()), "All good");
   }

   #[test]
   fn nothing_new_keeps_the_last_status() {
      let offer = Offer::none(Some("Checked a minute ago".to_owned()));
      assert_eq!(
         (offer.text.as_str(), offer.step),
         ("Checked a minute ago", Step::Check)
      );
   }

   #[test]
   fn plugins_come_before_a_new_loader() {
      let mut found = Update {
         loader:      None,
         loader_crcs: std::collections::BTreeMap::new(),
         plugins:     vec!["one".to_owned()],
         plugin_crcs: std::collections::BTreeMap::new(),
         origins:     std::collections::BTreeMap::new(),
      };
      let offer = Offer::of(&found, None).expect("an offer");
      assert!(
         offer.text.starts_with("Updates ready for 1 plugin: one"),
         "{}",
         offer.text
      );
      assert_eq!(offer.step, Step::Apply);
      found.plugins.clear();
      assert!(Offer::of(&found, None).is_none());
   }
}
