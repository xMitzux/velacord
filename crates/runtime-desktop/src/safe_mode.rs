use std::{
   path::{
      Path,
      PathBuf,
   },
   sync::OnceLock,
   time::Duration,
};

use crate::os::{
   DesktopOs as _,
   Os,
};

const LIMIT: u32 = 2;

const STEADY: Duration = Duration::from_secs(60);

const POLL: Duration = Duration::from_secs(5);

const HUNG_POLLS: u32 = 2;

const STREAK_FILE: &str = "unclean-starts";

const ASKED_FILE: &str = "safe-mode-next";

#[derive(Clone, Copy)]
pub enum Reason {
   Asked,
   Unclean,
}

static HOME: OnceLock<PathBuf> = OnceLock::new();
static REASON: OnceLock<Reason> = OnceLock::new();

pub fn begin(home: &Path) {
   let _ = HOME.set(home.to_path_buf());
   let asked = std::fs::remove_file(home.join(ASKED_FILE)).is_ok();
   let streak = std::fs::read_to_string(home.join(STREAK_FILE))
      .ok()
      .and_then(|text| text.trim().parse::<u32>().ok())
      .unwrap_or(0);
   let reason = if asked {
      Some(Reason::Asked)
   } else if streak >= LIMIT {
      Some(Reason::Unclean)
   } else {
      None
   };
   if let Some(reason) = reason {
      log::warn!("safe mode: plugins stay off this start ({streak} bad sessions in a row)");
      let _ = REASON.set(reason);
      phoenix_runtime::set_safe_mode(true);
   }
   write_streak(streak.saturating_add(1));
   unsafe { atexit(clean_exit) };
   let _ = std::thread::Builder::new()
      .name("velacord-safe-mode".to_owned())
      .spawn(move || watch(streak));
}

pub fn reason() -> Option<Reason> {
   REASON.get().copied()
}

pub fn restart_without_plugins() {
   let Some(home) = HOME.get() else {
      return;
   };
   if let Err(err) = std::fs::write(home.join(ASKED_FILE), "") {
      log::warn!("safe mode: {err}");
      phoenix_ui_desktop::toast("Couldn't restart without plugins. Try again.");
      return;
   }
   if let Err(err) = crate::recovery::restart() {
      let _ = std::fs::remove_file(home.join(ASKED_FILE));
      log::warn!("safe mode: restart: {err}");
      phoenix_ui_desktop::toast("Couldn't restart without plugins. Close Discord and open it again.");
   }
}

fn watch(streak: u32) {
   std::thread::sleep(STEADY);
   write_streak(0);
   let (mut hung, mut frozen) = (0, false);
   loop {
      std::thread::sleep(POLL);
      hung = if Os::hung() { hung + 1 } else { 0 };
      if hung >= HUNG_POLLS && !frozen {
         log::warn!("safe mode: Discord's window stopped answering");
         write_streak(streak.saturating_add(1));
         frozen = true;
      } else if hung == 0 && frozen {
         log::info!("safe mode: Discord's window answers again");
         write_streak(0);
         frozen = false;
      }
   }
}

fn write_streak(streak: u32) {
   let Some(home) = HOME.get() else {
      return;
   };
   if let Err(err) = std::fs::write(home.join(STREAK_FILE), streak.to_string()) {
      log::warn!("safe mode: {STREAK_FILE}: {err}");
   }
}

extern "C" fn clean_exit() {
   write_streak(0);
}

unsafe extern "C" {
   fn atexit(callback: extern "C" fn()) -> i32;
}
