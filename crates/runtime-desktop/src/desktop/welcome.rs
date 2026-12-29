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
   TrayConfig,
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
};

const CHECK_EVERY: Duration = Duration::from_hours(1);
const CHECK_AGAIN: Duration = Duration::from_mins(1);

pub fn started() {
   looks::follow_theme_plugins();
   let Some(state) = phoenix_runtime::state() else {
      return;
   };
   let plugins_dir = state.plugins_dir();
   if let Err(err) = fs::create_dir_all(&plugins_dir) {
      log::warn!("{}: {err}", plugins_dir.display());
   }
   remote::require_token(&plugins_dir.with_file_name("debug-shell-token"));
   if env::var_os("VELACORD_DEVTOOLS").is_some() {
      open_shell();
   }
   ui::start_tray(TrayConfig {
      plugins_dir,
      devtools_url: Arc::new(open_shell),
      on_check_updates: Some(Arc::new(update::check_now)),
      on_reload_all: Some(Arc::new(phoenix_runtime::reload_all)),
      on_safe_restart: Some(Arc::new(safe_mode::start_safely)),
   });
   match safe_mode::reason() {
      Some(reason) => ui::notify("Velacord safe mode", Some(why_paused(reason))),
      None => greet(),
   }
   phoenix_runtime::hidden_channels::check();
   thread::spawn(discord_version::check);
   claimed("links stay", ui::claim_links());
   claimed("startup stays", ui::claim_startup());
   managed::applied();
   #[cfg(windows)]
   crate::frame_limit::follow_settings();

   let config = config::load();
   if config.auto_update {
      thread::spawn(keep_updated);
   }
   if !health::snapshot().critical_failures().is_empty() {
      recovery::start();
   } else if !config.welcomed {
      onboarding::start();
   }
}

fn open_shell() -> String {
   remote::set_flag(true);
   remote::ensure_started();
   remote::dashboard_url()
}

const fn why_paused(reason: Reason) -> &'static str {
   match reason {
      Reason::Asked => {
         "You restarted without plugins. Plugins are off for this start. Restart Discord to load \
          them again."
      },
      Reason::Unclean => {
         "Discord crashed twice in a row, so Velacord paused itself and Discord runs as usual. \
          Velacord turns back on by itself with its next update."
      },
   }
}

fn greet() {
   let shortcut = ui::DEVTOOLS_SHORTCUT;
   let body = format!("Open User Settings -> Velacord, or press {shortcut} for DevTools");
   if phoenix_runtime::first_time("ready-notice", &body) {
      ui::notify("Velacord ready", Some(&body));
   }
   thread::spawn(badge_question::ask);
   phoenix_runtime::missing::offer();
   phoenix_runtime::badge_exit::check();
}

fn claimed(what: &str, outcome: Result<(), ui::Error>) {
   match outcome {
      Ok(()) | Err(ui::Error::Unsupported) => {},
      Err(err) => log::info!("discord {what} with Discord: {err}"),
   }
}

fn keep_updated() {
   update::check_and_update();
   recovery::refresh_launcher();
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
