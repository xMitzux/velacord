use std::sync::Arc;

use phoenix_runtime::{
   Error,
   installer::Installed,
   repos,
   update,
};
use phoenix_ui_desktop::toast;

use super::words;
use crate::{
   gpui_theme,
   modal,
   settings,
};

const INVITE: &str = "https://velacord.dev";

pub(super) fn open_invite() {
   if let Err(err) = phoenix_ui_desktop::open_url(INVITE) {
      log::warn!("velacord: open invite: {err}");
   }
}

pub(super) fn copy(text: &str, done: &str) {
   match phoenix_ui_desktop::copy(text) {
      Ok(()) => toast(done),
      Err(err) => {
         log::warn!("velacord settings: copy: {err}");
         toast("Couldn't copy that. Try again.");
      },
   }
}

pub(super) fn restart_discord() {
   let Some(platform) = phoenix_runtime::platform() else {
      return;
   };
   if let Err(err) = platform.restart() {
      log::warn!("velacord settings: restart: {err:?}");
      toast("Couldn't restart Discord. Close it and open it again.");
   }
}

pub(super) fn restart_velacord() {
   crate::safe_mode::leave();
   crate::restart_after_update();
}

pub(super) fn turn_all_plugins(on: bool) {
   let others = phoenix_runtime::plugins()
      .into_iter()
      .filter(|plugin| plugin.state.supported() && plugin.state.is_on() != on);
   for plugin in others {
      phoenix_runtime::set_enabled(&plugin.name, on);
   }
   modal::force_redraw();
}

pub(super) fn open_plugins_folder() {
   if let Some(state) = phoenix_runtime::state() {
      gpui_theme::open_dir(&state.plugins_dir());
   }
}

fn report(result: Result<Installed, Error>, what: &str) {
   match result {
      Ok(installed) => {
         log::info!("velacord settings: {installed} ({what})");
         toast(&installed.to_string());
         settings::refresh();
      },
      Err(Error::Declined { .. }) => {},
      Err(err) => {
         log::warn!("velacord settings: install {what}: {err}");
         toast(&words::with_reason(
            "Couldn't install the plugin",
            &err.to_string(),
            "Check the file or link and try again.",
         ));
      },
   }
}

pub(super) fn install_from_file() {
   if let Some((file, bytes)) = phoenix_ui_desktop::pick_plugin_file() {
      report(phoenix_runtime::install_file(&file, bytes), &file);
   }
}

pub(super) fn install_listed(name: &str) {
   report(update::install_listed(name), name);
}

pub(super) fn install_from(repo: &str, name: &str) {
   match repos::find(repo, name) {
      Some(item) => report(update::install_item(&item), name),
      None => toast(&format!("{name} is no longer in that repository")),
   }
}

pub(super) fn uninstall(name: &str) {
   if let Err(err) = phoenix_runtime::uninstall(name) {
      log::warn!("velacord settings: uninstall {name}: {err}");
   }
}

pub(super) fn refresh_catalog() {
   update::refresh_catalog();
   repos::fetch_all(true);
}

fn add_repository(text: &str) {
   match repos::add(text) {
      Ok(url) => toast(&format!("Added repository {}", repos::label(&url))),
      Err(err) => {
         log::warn!("velacord settings: add repository: {err}");
         toast("Couldn't add that repository. Check the link and try again.");
      },
   }
}

pub(super) fn ask_for_repository() {
   modal::open_prompt(modal::Prompt {
      title:     "Plugin repository: an https:// index URL or a GitHub owner/repo".to_owned(),
      on_submit: Arc::new(|text| add_repository(&text)),
   });
}

pub(super) fn remove_repository(url: &str) {
   if let Err(err) = repos::remove(url) {
      log::warn!("velacord settings: remove repository {url}: {err}");
      toast("Couldn't remove that repository. Try again.");
   }
}
