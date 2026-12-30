use phoenix_runtime::{
   Error,
   installer::Installed,
   repos,
   update,
};
use phoenix_ui_desktop::toast;

use super::words;
use crate::{
   modal,
   settings,
   threads,
   window_theme,
};

const INVITE: &str = "https://velacord.dev";

pub(super) fn open_invite() {
   if let Err(err) = phoenix_ui_desktop::follow_link(INVITE) {
      log::warn!("opening the invite failed: {err}");
   }
}

pub(super) fn copy(text: &str, done: &str) {
   match phoenix_ui_desktop::copy(text) {
      Ok(()) => toast(done),
      Err(err) => {
         log::warn!("settings page: copying failed: {err}");
         toast("Couldn't copy that. Try again.");
      },
   }
}

pub(super) fn restart_discord() {
   let Some(platform) = phoenix_runtime::platform() else {
      return;
   };
   if let Err(err) = platform.restart() {
      log::warn!("settings page: restarting failed: {err:?}");
      toast("Couldn't restart Discord. Close it and open it again.");
   }
}

pub(super) fn restart_velacord() {
   crate::safe_mode::leave();
   crate::restart_for_update();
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
      window_theme::show_directory(&state.folder_for_plugins());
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
         log::warn!("settings page: installing {what} failed: {err}");
         toast(&words::with_reason(
            "Couldn't install the plugin",
            &err.to_string(),
            "Check the file or link and try again.",
         ));
      },
   }
}

pub(super) fn install_from_file() {
   if let Some((file, bytes)) = phoenix_ui_desktop::choose_plugin_file() {
      report(phoenix_runtime::add_from_file(&file, bytes), &file);
   }
}

pub(super) fn install_by_name(name: &str) {
   report(update::install_by_name(name), name);
}

pub(super) fn install_from(repo: &str, name: &str) {
   match repos::find(repo, name) {
      Some(item) => report(update::install_from_catalog(&item), name),
      None => toast(&format!("{name} was taken out of that repository")),
   }
}

pub(super) fn uninstall(name: String, yours: bool) {
   let work = threads::spawn("velacord-uninstall", move || uninstall_now(&name, yours));
   if let Err(err) = work {
      log::warn!("settings page: nothing can uninstall right now: {err}");
      toast("Couldn't uninstall that. Try again.");
   }
}

fn uninstall_now(name: &str, yours: bool) {
   let shown = phoenix_runtime::display::display_name(name);
   match phoenix_runtime::uninstall(name) {
      Ok(_) if yours => toast(&format!("{shown} is uninstalled")),
      Ok(_) => {
         toast(&format!(
            "{shown} is uninstalled. The Plugin Catalog still has it."
         ))
      },
      Err(err) => {
         log::warn!("settings page: removing {name} failed: {err}");
         toast(&words::with_reason(
            &format!("Couldn't uninstall {shown}"),
            &err.to_string(),
            "Restart Discord and try again.",
         ));
      },
   }
   settings::refresh();
}

pub(super) fn refresh_catalog() {
   update::refresh_catalog();
   repos::load_each(true);
}

fn add_repository(text: &str) {
   match repos::add(text) {
      Ok(url) => toast(&format!("{} is on your list now", repos::label(&url))),
      Err(err) => {
         log::warn!("settings page: the repository wasn't added: {err}");
         toast("Couldn't add that repository. Check the link and try again.");
      },
   }
}

pub(super) fn ask_for_repository() {
   let title = "https:// address of an index, or owner/repo on GitHub";
   modal::ask_for_text(title, |text| add_repository(&text));
}

pub(super) fn remove_repository(url: &str) {
   if let Err(err) = repos::remove(url) {
      log::warn!("settings page: {url} wasn't removed: {err}");
      toast("Couldn't remove that repository. Try again.");
   }
}
