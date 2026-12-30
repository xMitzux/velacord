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
   raw::BareBox,
   words,
};
use crate::{
   build_guard::{
      self,
      Gate,
   },
   config::{
      self,
      StarterConfig,
   },
   health,
   modal::{
      self,
      DialogButton,
      DialogSection,
      PageDialogSpec,
   },
   recovery,
   safe_mode,
   settings,
   whats_new,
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

fn divided(ui: &Ui, card: &Card, rows: impl IntoIterator<Item = BareBox>) -> BareBox {
   let mut rows = rows.into_iter();
   let card = ui.card(card).with_all(rows.next());
   rows.fold(card, |card, row| card.with(ui.divider()).with(row))
}

pub(super) fn draw(ui: &Ui, root: BareBox) -> BareBox {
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

fn change_config(change: impl FnOnce(&mut StarterConfig)) {
   config::update(change);
   std::thread::spawn(config::store_or_warn);
   settings::refresh();
}

fn setting(set: fn(&mut StarterConfig, bool)) -> OnTurn {
   Arc::new(move |on| change_config(|config| set(config, on)))
}

fn developer(ui: &Ui) -> Vec<BareBox> {
   let mut rows = Vec::new();
   if insider() {
      rows.push(ui.switch(
         "velacord-staff-unlock",
         "Staff Unlock",
         Some("Shows settings, experiments and menus that only Discord's staff gets to see."),
         phoenix_runtime::is_staff_allowed(),
         Arc::new(phoenix_runtime::allow_staff),
      ));
      rows.push(ui.switch(
         "velacord-developer-mode",
         "Developer Mode",
         Some(
            "Opens tools without support, like installing any Windows build of Discord. Nobody \
             can help you with problems while this is on.",
         ),
         config::load().developer_mode,
         Arc::new(turn_developer_mode),
      ));
      let about = format!(
         "See live logs, network requests and plugins ({}).",
         phoenix_ui_desktop::SHORTCUT_FOR_DEVTOOLS
      );
      let open = click(phoenix_ui_desktop::bring_up_devtools);
      rows.push(ui.row_with_action(
         "Console and DevTools",
         &about,
         Button::medium("velacord-open-devtools", "Open DevTools", open),
      ));
   }
   rows.push(safe_mode_row(ui));
   rows
}

fn turn_developer_mode(on: bool) {
   if on {
      ask_for_developer_mode();
      settings::refresh();
   } else {
      change_config(|config| config.developer_mode = false);
      log::info!("Developer mode is off again");
   }
}

fn safe_mode_row(ui: &Ui) -> BareBox {
   let about = if safe_mode::features_off() {
      "Discord crashed twice in a row, so Velacord is paused. It turns back on by itself with its \
       next update. Restart to try it now."
   } else if safe_mode::reason().is_some() {
      "Nothing from your plugins runs right now. Restart and they're back."
   } else {
      "Starts Discord once with every plugin off, so you can find out which one crashes or freezes \
       it. Your choices stay saved."
   };
   let (label, run) = if safe_mode::reason().is_some() {
      ("Restart Normally", click(commands::restart_velacord))
   } else {
      (
         "Restart With Plugins Off",
         click_apart(safe_mode::start_safely),
      )
   };
   let button = Button::medium("velacord-safe-mode", label, run);
   ui.row_with_action("Safe Mode", about, button)
}

fn uninstall(ui: &Ui) -> Vec<BareBox> {
   let ask = click_apart(crate::removal::ask);
   vec![ui.row_with_action(
      "Uninstall Velacord",
      "Remove Velacord from this computer. Discord and your login stay. You are asked first, and \
       you choose if your settings are deleted too.",
      Button::medium("velacord-uninstall", "Uninstall", ask).critical(),
   )]
}

fn startup(ui: &Ui) -> Vec<BareBox> {
   let config = config::load();
   let mut rows = vec![ui.switch(
      "velacord-auto-start",
      "Open with your computer",
      Some("Discord and Velacord start as soon as you sign in."),
      config.auto_start,
      setting(|config, on| config.auto_start = on),
   )];
   #[cfg(windows)]
   rows.push(ui.switch(
      "velacord-start-minimized",
      "Stay in the tray at first",
      Some("When Windows starts Velacord, Discord waits in the system tray instead of opening."),
      config.start_minimized,
      setting(|config, on| config.start_minimized = on),
   ));
   rows.push(ui.switch(
      "velacord-auto-update",
      "Keep Velacord up to date",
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

fn missing_extras(ui: &Ui) -> Option<BareBox> {
   let missing = health::snapshot().broken_features();
   if missing.is_empty() {
      return None;
   }
   let names: Vec<_> = missing.iter().map(|patch| patch.name).collect();
   let names = health::friendly_list(&names);
   let about = format!(
      "A few extras are not available in this Discord version yet: {names}. Everything else \
       works, and they come back on their own once Velacord supports this version."
   );
   Some(ui.kit.block_of_text("Check Discord's version", &about))
}

fn ask_for_developer_mode() {
   let page = Arc::new(OnceLock::new());
   let shown = Arc::clone(&page);
   let turn_on = move || {
      if let Some(shown) = shown.get() {
         modal::take_page_down(*shown);
      }
      change_config(|config| config.developer_mode = true);
      log::warn!("Developer mode is on now");
   };
   let about = "Developer Mode opens tools nobody supports, such as untested or older Discord \
                builds straight from the manifests. A build like that can break Velacord's \
                patches or crash Discord.\n\nAs long as it's on, you're on your own with problems.";
   let id = modal::open_page(PageDialogSpec {
      title:    "Turn on Developer Mode?".to_owned(),
      sections: vec![
         DialogSection::Text {
            title: Some("You won't get help while it's on".to_owned()),
            text:  about.to_owned(),
         },
         DialogSection::Footer(vec![DialogButton {
            label:    "Enable Developer Mode".to_owned(),
            danger:   true,
            primary:  false,
            on_press: Arc::new(turn_on),
         }]),
      ],
   });
   page.get_or_init(|| id);
}

pub(super) fn updates(ui: &Ui) -> BareBox {
   let Offer { text, step } = Offer::now();
   let own = [update_row(ui, &text, step), channel(ui)];
   let help = ui.row_with_action(
      "Velacord on Discord",
      "Ask questions, report bugs and hear about new versions.",
      Button::medium(
         "velacord-join-server",
         "Join Server",
         click(commands::open_invite),
      ),
   );
   let rows = own.into_iter().chain(discord::rows(ui)).chain([help]);
   divided(ui, &card(10.0), rows)
}

fn update_row(ui: &Ui, text: &str, step: Step) -> BareBox {
   let whats_new = click_apart(whats_new::open);
   let buttons = ui.buttons(ui.row(8.0), [
      Button::medium("velacord-whats-new", "What's new", whats_new),
      step.button(),
   ]);
   let about = ui.kit.block_of_text("Velacord Updates", text);
   let about = about.styled(super::style::Style::shrinks_to_nothing);
   let buttons = buttons.styled(|s| s.shrink(0.0));
   ui.spread_row(16.0).with(about).with(buttons)
}

fn channel(ui: &Ui) -> BareBox {
   let (chosen, active) = (config::load().channel, update::channel());
   let gate = build_guard::gate();
   let about = if matches!(gate, Gate::Checking) {
      "Looking up which Discord Prerelease needs...".to_owned()
   } else if chosen != active {
      let (now, then) = (active.label(), chosen.label());
      format!("{now} is running. After the next restart it's {then}.")
   } else if active == Channel::Prerelease {
      let build = update::VERSION;
      format!("You're on Prerelease (build {build}). Switch this off to return to Stable.")
   } else {
      "Brings you Velacord builds before everyone else gets them. One can be broken: if it doesn't \
       start, run the installer or the launcher with --channel stable."
         .to_owned()
   };
   let ask = |on| {
      build_guard::request(if on {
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
      "Velacord's starter gets it from {} the next time Discord opens.",
      chosen.label()
   );
   let button = Button::medium("velacord-channel-restart", "Restart Discord", restart);
   stack.with(ui.row_with_action("Restart Needed", &about, button.primary()))
}

fn gate_rows(ui: &Ui, gate: &Gate) -> Vec<BareBox> {
   let cancel = |id| Button::medium(id, "Cancel", click(build_guard::cancel));
   match gate {
      Gate::Offer(pin) => {
         let (title, about) = build_guard::words_of_offer(pin);
         let download = click(build_guard::download);
         let buttons = [
            Button::medium("velacord-channel-download", "Download", download).primary(),
            cancel("velacord-channel-cancel"),
         ];
         vec![
            ui.kit.block_of_text(&title, &about),
            ui.buttons(ui.row(8.0), buttons),
         ]
      },
      #[cfg(any(windows, target_os = "linux"))]
      Gate::Preparing(pin) => {
         let title = format!("Prerelease gets Discord {} now", pin.version);
         let (about, done) = discord::progress();
         vec![
            ui.row_with_action(&title, &about, cancel("velacord-channel-staging")),
            ui.bar_of_progress(done),
         ]
      },
      Gate::Refused(why) => vec![ui.kit.block_of_text("The channel stayed the same", why)],
      Gate::Note(note) => vec![ui.kit.block_of_text("Discord", note)],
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
         Self::Wait => ("Working...", click(update::look_right_now)),
         Self::Check => ("Check for Updates", click(update::look_right_now)),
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
         let text = status.unwrap_or_else(|| "Looking for updates...".to_owned());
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
      let released = || format!("You have the newest Velacord, {RELEASE} (build {build}).");
      let noted = |note| format!("{note}. This is Velacord {RELEASE}, build {build}.");
      let text = status.unwrap_or_else(|| note_for_developers().map_or_else(released, noted));
      Self::new(text, Step::Check)
   }

   fn of(found: &Update, status: Option<&str>) -> Option<Self> {
      let version = found.loader.as_deref();
      let or_status = |text: String| status.map_or(text, str::to_owned);
      if let Some(version) = version {
         if crate::waits_for_restart(found) {
            let text = format!("Velacord {version} is waiting. A restart puts it in place.");
            return Some(Self::new(text, Step::Restart));
         }
         let kept = crate::managed::kept(version);
         if let Some(why) = kept.filter(|_| !crate::has_newest_loader(version)) {
            let why = why.describe();
            let text = format!(
               "Velacord {version} was put in place, but Discord came back without it: {why}."
            );
            return Some(Self::new(or_status(text), Step::Apply));
         }
      }
      if !found.plugins.is_empty() {
         let ready = format!("Updates ready for {}", crate::plugin_count(&found.plugins));
         let more = version
            .map(|version| format!("Velacord {version} is out{}", hint(version)))
            .or_else(note_for_developers);
         let text = more.map_or_else(|| ready.clone(), |more| format!("{ready} · {more}"));
         return Some(Self::new(text, Step::Apply));
      }
      let version = version?;
      Some(if recovery::does_place_loader() {
         let text = format!("There's a new version, Velacord {version}.");
         Self::new(or_status(text), Step::Apply)
      } else {
         let text = format!("Velacord {version} is out. Restart Discord to get it.");
         Self::new(text, Step::Check)
      })
   }
}

fn hint(version: &str) -> &'static str {
   if crate::has_newest_loader(version) {
      " (needs a restart)"
   } else if recovery::does_place_loader() {
      ""
   } else {
      " (comes with a restart)"
   }
}

fn note_for_developers() -> Option<String> {
   crate::managed::loader().updates().note_for_developers()
}

fn friendly(status: String) -> String {
   let Some((what, reason)) = status.split_once(" failed: ") else {
      return status;
   };
   if what == "Looking for updates" {
      let hint = "Check your internet connection and try again.";
      return words::with_reason("Looking for updates didn't work", reason, hint);
   }
   words::with_reason(&format!("{what} didn't work"), reason, "Try again later.")
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn a_failed_check_is_told_in_plain_words() {
      let told = friendly("Looking for updates failed: no route".to_owned());
      assert!(
         told.starts_with("Looking for updates didn't work"),
         "{told}"
      );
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
         core_sums:   std::collections::BTreeMap::new(),
         plugins:     vec!["one".to_owned()],
         plugin_sums: std::collections::BTreeMap::new(),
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
