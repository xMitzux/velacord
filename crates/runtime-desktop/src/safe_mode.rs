use std::{
   path::{
      Path,
      PathBuf,
   },
   sync::OnceLock,
   time::Duration,
};

use crate::os;

const LIMIT: u32 = 2;

const STEADY: Duration = Duration::from_secs(60);

const POLL: Duration = Duration::from_secs(5);

const HUNG_CHECKS: u32 = 2;

const STARTS_FILE: &str = "unclean-starts";

const WISH_FILE: &str = "safe-mode-next";

const PAUSED_FILE: &str = "paused-for";

const CRASH_FILE: &str = "last-crash.txt";

const SURVIVED_FILE: &str = "survived-crash.txt";

const STEADY_MARK: &str = "steady";

const HEALTHY: Duration = Duration::from_mins(30);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
   Asked,
   Unclean,
}

static HOME: OnceLock<PathBuf> = OnceLock::new();
static CAUSE: OnceLock<Reason> = OnceLock::new();
static DECIDED: OnceLock<()> = OnceLock::new();
static STARTED: OnceLock<()> = OnceLock::new();
static PRIOR: OnceLock<u32> = OnceLock::new();

pub fn decide(home: &Path) {
   if DECIDED.set(()).is_err() {
      return;
   }
   let _ = HOME.set(home.to_path_buf());
   let asked = std::fs::remove_file(home.join(WISH_FILE)).is_ok();
   let streak = read_streak(home);
   let key = current_key();
   let paused_for = std::fs::read_to_string(home.join(PAUSED_FILE)).ok();
   let reason = choose(asked, streak, &key, paused_for.as_deref());
   match reason {
      Some(Reason::Unclean) => {
         if paused_for.as_deref() != Some(key.as_str())
            && let Err(err) = std::fs::write(home.join(PAUSED_FILE), &key)
         {
            log::warn!("safe mode: {PAUSED_FILE}: {err}");
         }
      },
      None if paused_for.is_some() => {
         log::info!("safe mode: Discord or Velacord changed, trying everything again");
         let _ = std::fs::remove_file(home.join(PAUSED_FILE));
      },
      _ => {},
   }
   if let Some(reason) = reason {
      log::warn!("safe mode: {reason:?}, {streak} bad sessions in a row");
      let _ = CAUSE.set(reason);
      phoenix_runtime::set_safe_mode(true);
   }
   let _ = PRIOR.set(streak);
   save_streak(streak.saturating_add(1));
}

pub fn begin(home: &Path) {
   decide(home);
   if STARTED.set(()).is_err() {
      return;
   }
   let streak = PRIOR.get().copied().unwrap_or(0);
   unsafe { atexit(clean_exit) };
   let _ = std::thread::Builder::new()
      .name("velacord-safe-mode".to_owned())
      .spawn(move || watch(streak));
}

fn choose(asked: bool, streak: u32, key: &str, paused_for: Option<&str>) -> Option<Reason> {
   if asked {
      Some(Reason::Asked)
   } else if streak >= LIMIT || paused_for == Some(key) {
      Some(Reason::Unclean)
   } else {
      None
   }
}

fn read_streak(home: &Path) -> u32 {
   let path = home.join(STARTS_FILE);
   let text = std::fs::read_to_string(&path).unwrap_or_default();
   let (count, steady) = match text.trim().strip_suffix(STEADY_MARK) {
      Some(count) => (count.trim(), true),
      None => (text.trim(), false),
   };
   let streak = count.parse::<u32>().unwrap_or(0);
   let modified = |path: &Path| {
      std::fs::metadata(path)
         .and_then(|meta| meta.modified())
         .ok()
   };
   match (modified(&home.join(CRASH_FILE)), modified(&path)) {
      (Some(crashed), Some(written)) if steady && crashed > written => streak.saturating_add(1),
      _ => streak,
   }
}

fn current_key() -> String {
   let exe = std::env::current_exe()
      .and_then(std::fs::metadata)
      .map(|meta| {
         let changed = meta
            .modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |time| time.as_secs());
         format!("{} {changed}", meta.len())
      })
      .unwrap_or_default();
   format!("{} {exe}", phoenix_runtime::update::VERSION)
}

#[must_use]
pub fn features_off() -> bool {
   matches!(CAUSE.get(), Some(Reason::Unclean))
}

pub fn leave() {
   if let Some(home) = HOME.get() {
      let _ = std::fs::remove_file(home.join(PAUSED_FILE));
      save_streak(0);
   }
}

pub fn reason() -> Option<Reason> {
   CAUSE.get().copied()
}

pub fn start_safely() {
   let Some(home) = HOME.get() else {
      return;
   };
   if let Err(err) = std::fs::write(home.join(WISH_FILE), "") {
      log::warn!("safe mode: {err}");
      phoenix_ui_desktop::toast("Couldn't restart without plugins. Try again.");
      return;
   }
   if let Err(err) = crate::recovery::restart() {
      let _ = std::fs::remove_file(home.join(WISH_FILE));
      log::warn!("safe mode: restart: {err}");
      phoenix_ui_desktop::toast(
         "Couldn't restart without plugins. Close Discord and open it again.",
      );
   }
}

fn watch(streak: u32) {
   std::thread::sleep(STEADY);
   write_steady(streak);
   let started = std::time::Instant::now();
   let mut healthy = false;
   let (mut hung, mut frozen) = (0, false);
   loop {
      std::thread::sleep(POLL);
      set_aside_survived_crash();
      if !healthy && !frozen && started.elapsed() >= HEALTHY {
         write_steady(0);
         healthy = true;
      }
      hung = if os::hung() { hung + 1 } else { 0 };
      if hung >= HUNG_CHECKS && !frozen {
         log::warn!("safe mode: Discord's window stopped answering");
         save_streak(streak.saturating_add(1));
         frozen = true;
      } else if hung == 0 && frozen {
         log::info!("safe mode: Discord's window answers again");
         write_steady(streak);
         frozen = false;
      }
   }
}

fn set_aside_survived_crash() {
   if let Some(home) = HOME.get() {
      set_aside_in(home);
   }
}

fn set_aside_in(home: &Path) {
   let crash = home.join(CRASH_FILE);
   if crash.is_file() {
      match std::fs::rename(&crash, home.join(SURVIVED_FILE)) {
         Ok(()) => {
            log::info!(
               "safe mode: Discord kept running after a caught access violation, not counted as a \
                crash"
            )
         },
         Err(err) => log::warn!("safe mode: {SURVIVED_FILE}: {err}"),
      }
   }
}

fn save_streak(streak: u32) {
   save(&streak.to_string());
}

fn write_steady(streak: u32) {
   save(&format!("{streak} {STEADY_MARK}"));
}

fn save(text: &str) {
   let Some(home) = HOME.get() else {
      return;
   };
   let written =
      std::fs::create_dir_all(home).and_then(|()| std::fs::write(home.join(STARTS_FILE), text));
   if let Err(err) = written {
      log::warn!("safe mode: {STARTS_FILE}: {err}");
   }
}

extern "C" fn clean_exit() {
   save_streak(0);
}

unsafe extern "C" {
   fn atexit(callback: extern "C" fn()) -> i32;
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn two_crashes_pause_and_the_pause_stays_for_the_same_builds() {
      assert_eq!(choose(false, 2, "a", None), Some(Reason::Unclean));
      assert_eq!(choose(false, 0, "a", Some("a")), Some(Reason::Unclean));
   }

   #[test]
   fn a_new_discord_or_velacord_build_tries_everything_again() {
      assert_eq!(choose(false, 0, "b", Some("a")), None);
      assert_eq!(choose(false, 1, "a", None), None);
   }

   #[test]
   fn asking_for_safe_mode_only_turns_plugins_off() {
      assert_eq!(choose(true, 5, "a", Some("a")), Some(Reason::Asked));
   }

   #[test]
   fn a_crash_after_the_first_minute_still_counts() {
      let home = std::env::temp_dir().join(format!("velacord-safe-{}", std::process::id()));
      let _ = std::fs::remove_dir_all(&home);
      std::fs::create_dir_all(&home).unwrap();
      let wait = || std::thread::sleep(Duration::from_millis(1100));
      std::fs::write(home.join(STARTS_FILE), "1").unwrap();
      wait();
      std::fs::write(home.join(CRASH_FILE), "access violation").unwrap();
      assert_eq!(read_streak(&home), 1, "an early crash is counted once");
      std::fs::write(home.join(STARTS_FILE), "0 steady").unwrap();
      assert_eq!(read_streak(&home), 0);
      wait();
      std::fs::write(home.join(CRASH_FILE), "access violation").unwrap();
      assert_eq!(read_streak(&home), 1, "a late crash counts");
      std::fs::write(home.join(STARTS_FILE), "1 steady").unwrap();
      wait();
      std::fs::write(home.join(CRASH_FILE), "access violation").unwrap();
      assert_eq!(
         read_streak(&home),
         2,
         "two late crashes in a row pause Velacord"
      );
      std::fs::remove_dir_all(home).unwrap();
   }

   #[test]
   fn a_caught_access_violation_discord_survives_does_not_count() {
      let home = std::env::temp_dir().join(format!("velacord-survived-{}", std::process::id()));
      let _ = std::fs::remove_dir_all(&home);
      std::fs::create_dir_all(&home).unwrap();
      std::fs::write(home.join(STARTS_FILE), "1 steady").unwrap();
      std::thread::sleep(Duration::from_millis(1100));
      std::fs::write(home.join(CRASH_FILE), "access violation").unwrap();
      set_aside_in(&home);
      assert_eq!(read_streak(&home), 1);
      assert!(home.join(SURVIVED_FILE).is_file() && !home.join(CRASH_FILE).exists());
      std::fs::remove_dir_all(home).unwrap();
   }
}
