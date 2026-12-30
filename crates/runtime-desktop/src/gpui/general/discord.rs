use super::super::{
   actions::{
      CalledOnClick,
      click,
   },
   chrome::{
      Button,
      Choice,
      Ui,
   },
   raw::{
      BareBox,
      share_done,
   },
};
use crate::{
   build_guard::{
      self,
      Gate,
   },
   config,
   modal,
   own_discord::{
      self as discord,
      CatalogBuild,
      ListState,
      State,
   },
};

pub(super) fn rows(ui: &Ui) -> Vec<BareBox> {
   let mut rows = Vec::new();
   if !matches!(build_guard::gate(), Gate::Preparing(_)) {
      rows.push(update(ui));
   }
   if config::load().developer_mode {
      rows.push(builds(ui));
   }
   rows
}

pub(super) fn restart() -> Option<CalledOnClick> {
   let ready = matches!(discord::state(), State::Ready(_));
   ready.then(|| click(discord::restart))
}

pub(super) fn progress() -> (String, f32) {
   let (about, done) = discord::describe(&discord::state());
   (about, done.unwrap_or(0.0))
}

fn update(ui: &Ui) -> BareBox {
   let state = discord::state();
   if matches!(state, State::Unchecked) {
      discord::check();
   }
   let (about, done) = discord::describe(&state);
   let primary = matches!(state, State::Available(_) | State::Ready(_));
   let (label, run): (_, fn()) = match state {
      State::Available(_) => ("Download", discord::download),
      State::Ready(_) => ("Restart Discord", discord::restart),
      State::Downloading { .. } => ("Cancel", discord::cancel),
      State::Unchecked | State::Checking => ("Checking...", discord::check),
      State::Unpacking(_) => ("Working...", discord::check),
      State::Failed(_) => ("Try Again", discord::check),
      _ => ("Check Again", discord::check),
   };
   let button = Button::medium("velacord-discord-update", label, click(run)).primary_if(primary);
   let row = ui.row_with_action("Discord", &about, button);
   match done {
      Some(done) => ui.stack(8.0).with(row).with(ui.bar_of_progress(done)),
      None => row,
   }
}

fn builds(ui: &Ui) -> BareBox {
   const TITLE: &str = "Discord builds from the manifests";
   let state = discord::manifests();
   if matches!(state, ListState::Unchecked) {
      discord::reload_builds();
   }
   let stack = ui.stack(10.0);
   let refresh = click(discord::reload_builds);
   let ListState::Loaded { catalog, selected } = state else {
      let about = "Asking Discord for its builds (canary, development, ptb, stable) and looking \
                   up the one Velacord wants...";
      let id = "velacord-discord-manifest-loading";
      let button = Button::medium(id, "Loading...", refresh);
      return stack.with(ui.row_with_action(TITLE, about, button));
   };
   let about = "Developer Mode: pick any build Discord offers, older ones and other channels too, \
                or type a channel and a version.";
   let stack = stack.with(ui.kit.block_of_text(TITLE, about));

   let install = (!catalog.entries.is_empty()).then(|| {
      let label = if discord::busy() {
         "Working..."
      } else {
         "Install"
      };
      let run = click(discord::install_chosen_build);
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
   stack: BareBox,
   entries: &[CatalogBuild],
   selected: usize,
   buttons: BareBox,
) -> BareBox {
   let options = entries.iter().enumerate().map(|(at, entry)| {
      let pick = click(move || discord::choose_build(at));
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
      return phoenix_ui_desktop::toast("Discord is already being downloaded.");
   }
   let known = discord::known_builds();
   let title = "Write the channel first, then the version: canary 2.0.100809 or development 2.0.1";
   modal::ask_for_text(title, move |typed| {
      discord::read_own_build(&typed, &known).map_or_else(
         |err| phoenix_ui_desktop::toast(&err),
         discord::install_build,
      );
   });
}
