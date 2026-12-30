use std::{
   env,
   fs,
   sync::Arc,
   thread,
   time::Duration,
};

use phoenix_runtime::{
   remote,
   update,
};
use phoenix_ui_desktop::{
   self as ui,
   TrayPlan,
};

use super::badge_question;
use crate::{
   config,
   discord_version,
   health,
   looks,
   managed,
   onboarding,
   recovery,
   safe_mode::{
      self,
      Reason,
   },
   whats_new,
};

const CHECK_EVERY: Duration = Duration::from_hours(1);
const CHECK_AGAIN: Duration = Duration::from_mins(1);

pub fn started() {
   looks::watch_theme_plugins();
   let Some(state) = phoenix_runtime::state() else {
      return;
   };
   let folder_for_plugins = state.folder_for_plugins();
   if let Err(err) = fs::create_dir_all(&folder_for_plugins) {
      log::warn!("{}: {err}", folder_for_plugins.display());
   }
   remote::check_token(&folder_for_plugins.with_file_name("debug-shell-token"));
   if env::var_os("VELACORD_DEVTOOLS").is_some() {
      open_shell();
   }
   ui::put_in_tray(TrayPlan {
      folder_for_plugins,
      devtools_url: Arc::new(open_shell),
      on_check_updates: Some(Arc::new(update::look_right_now)),
      on_reload_all: Some(Arc::new(phoenix_runtime::load_all_again)),
      on_safe_restart: Some(Arc::new(safe_mode::start_safely)),
   });
   match safe_mode::reason() {
      Some(reason) => ui::notify("Safe mode is on", Some(why_paused(reason))),
      None => {
         greet();
         whats_new::look_for_an_update(config::load().welcomed);
      },
   }
   phoenix_runtime::hidden_channels::check();
   thread::spawn(discord_version::check);
   claimed("links stay", ui::own_links());
   claimed("startup stays", ui::own_startup());
   managed::applied();
   #[cfg(windows)]
   crate::frame_limit::follow_settings();

   let config = config::load();
   if config.auto_update {
      thread::spawn(keep_updated);
   }
   if !health::snapshot().worst_failures().is_empty() {
      recovery::start();
   } else if !config.welcomed {
      onboarding::start();
   }
}

fn open_shell() -> String {
   remote::set_flag(true);
   remote::start_if_needed();
   remote::link_to_dashboard()
}

const fn why_paused(reason: Reason) -> &'static str {
   match reason {
      Reason::Asked => {
         "This start is without plugins, as you asked. Restart Discord and they're back."
      },
      Reason::Unclean => {
         "Discord crashed twice in a row, so Velacord paused itself and Discord runs as usual. \
          Velacord turns back on by itself with its next update."
      },
   }
}

fn greet() {
   let ready = format!(
      "You'll find it under User Settings, Velacord. {} opens DevTools.",
      ui::SHORTCUT_FOR_DEVTOOLS
   );
   if phoenix_runtime::only_once("ready-notice") {
      ui::notify("Velacord is running", Some(&ready));
   }
   thread::spawn(badge_question::ask);
   phoenix_runtime::missing::offer();
   phoenix_runtime::badge_exit::check();
}

fn claimed(what: &str, outcome: Result<(), ui::Error>) {
   match outcome {
      Ok(()) | Err(ui::Error::Unsupported) => {},
      Err(err) => log::info!("{what} in Discord's hands: {err}"),
   }
}

fn keep_updated() {
   update::check_and_update();
   recovery::renew_launcher();
   let mut again = CHECK_AGAIN;
   loop {
      let plugins_wait = phoenix_runtime::outdated()
         .into_values()
         .any(|wanted| wanted);
      thread::sleep(if plugins_wait { again } else { CHECK_EVERY });
      again = CHECK_EVERY.min(again * 2);
      if config::load().auto_update {
         update::check_and_update();
      }
   }
}
