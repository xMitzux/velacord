use std::sync::Arc;

use super::super::{
   actions::{
      OnClick,
      click,
   },
   chrome::{
      Button,
      Choice,
      Ui,
   },
   raw::{
      RawDiv,
      share_done,
   },
};
use crate::{
   channel_gate::{
      self,
      Gate,
   },
   config,
   discord_update::{
      self as discord,
      CatalogBuild,
      CatalogState,
      State,
   },
   modal,
};

pub(super) fn rows(ui: &Ui) -> Vec<RawDiv> {
   let mut rows = Vec::new();
   if !matches!(channel_gate::gate(), Gate::Preparing(_)) {
      rows.push(update(ui));
   }
   if config::load().developer_mode {
      rows.push(builds(ui));
   }
   rows
}

pub(super) fn restart() -> Option<OnClick> {
   let ready = matches!(discord::state(), State::Ready(_));
   ready.then(|| click(discord::restart))
}

pub(super) fn progress() -> (String, f32) {
   let (about, done) = discord::describe(&discord::state());
   (about, done.unwrap_or(0.0))
}

fn update(ui: &Ui) -> RawDiv {
   let state = discord::state();
   if matches!(state, State::Unchecked) {
      discord::check();
   }
   let (about, done) = discord::describe(&state);
   let (label, primary, run): (_, _, fn()) = match state {
      State::Available(_) => ("Download", true, discord::download),
      State::Ready(_) => ("Restart Discord", true, discord::restart),
      State::Downloading { .. } => ("Cancel", false, discord::cancel),
      State::Unchecked | State::Checking => ("Checking...", false, discord::check),
      State::Unpacking(_) => ("Working...", false, discord::check),
      State::Failed(_) => ("Try Again", false, discord::check),
      State::Current => ("Check Again", false, discord::check),
      #[cfg(target_os = "linux")]
      State::Unmanaged => ("Check Again", false, discord::check),
      #[cfg(windows)]
      State::ChannelInstall => ("Check Again", false, discord::check),
   };
   let button = Button::medium("velacord-discord-update", label, click(run)).primary_if(primary);
   let row = ui.action_row("Discord", &about, button);
   match done {
      Some(done) => ui.stack(8.0).with(row).with(ui.progress_bar(done)),
      None => row,
   }
}

fn builds(ui: &Ui) -> RawDiv {
   const TITLE: &str = "Discord Manifest Builds";
   let state = discord::manifests();
   if matches!(state, CatalogState::Unchecked) {
      discord::refresh_manifests();
   }
   let stack = ui.stack(10.0);
   let refresh = click(discord::refresh_manifests);
   let CatalogState::Loaded { catalog, selected } = state else {
      let about = "Fetching live Discord manifests (canary, development, ptb, stable) and \
                   Velacord's pinned build...";
      let id = "velacord-discord-manifest-loading";
      let button = Button::medium(id, "Loading...", refresh);
      return stack.with(ui.action_row(TITLE, about, button));
   };
   let about = "Developer Mode: select any Discord build from live manifests (including \
                downgrades and channel switches) or enter a custom channel and version.";
   let stack = stack.with(ui.kit.text_block(TITLE, about));

   let install = (!catalog.entries.is_empty()).then(|| {
      let label = if discord::busy() {
         "Working..."
      } else {
         "Install"
      };
      let run = click(discord::install_selected_manifest);
      Button::medium("velacord-discord-manifest-install", label, run).primary()
   });
   let others = [
      Button::medium(
         "velacord-discord-manifest-custom",
         "Custom...",
         click(ask_for_build),
      ),
      Button::medium("velacord-discord-manifest-refresh", "Refresh", refresh),
   ];
   let buttons = ui.buttons(ui.spread_row(8.0), install.into_iter().chain(others));
   if catalog.entries.is_empty() {
      stack.with(buttons)
   } else {
      pick_build(ui, stack, &catalog.entries, selected, buttons)
   }
}

fn pick_build(
   ui: &Ui,
   stack: RawDiv,
   entries: &[CatalogBuild],
   selected: usize,
   buttons: RawDiv,
) -> RawDiv {
   let options = entries.iter().enumerate().map(|(at, entry)| {
      let pick = click(move || discord::select_manifest(at));
      (entry.label.as_str(), pick)
   });
   let choice = Choice {
      id:      "velacord-discord-manifest-select",
      options: options.collect(),
      chosen:  Some(selected.min(entries.len().saturating_sub(1))),
      none:    "Select build",
   };
   let (picker, menu) = ui
      .native_choice(&choice, share_done(0.55))
      .map_or_else(|| ui.own_choice(&choice), |select| (select, None));
   let row = ui.spread_row(12.0).with(picker).with(buttons);
   stack.with(row).with_all(menu)
}

fn ask_for_build() {
   if discord::busy() {
      phoenix_ui_desktop::toast("A Discord download is already in progress.");
      return;
   }
   let known = discord::known_manifests();
   modal::open_prompt(modal::Prompt {
      title:     "Channel & version (e.g. canary 2.0.100809 or development 2.0.1)".to_owned(),
      on_submit: Arc::new(move |text| {
         match discord::parse_custom_manifest(&text, &known) {
            Ok(entry) => discord::install_manifest(entry),
            Err(err) => phoenix_ui_desktop::toast(&err),
         }
      }),
   });
}
