use std::{
   env,
   fs,
   io::ErrorKind,
   mem,
   path::{
      Path,
      PathBuf,
   },
   sync::OnceLock,
   thread,
   time::{
      Duration,
      Instant,
      UNIX_EPOCH,
   },
};

use crate::{
   os,
   switches::Flag,
   threads,
};

const STARTS_FILE: &str = "unclean-starts";
const WISH_FILE: &str = "safe-mode-next";
const PAUSED_FILE: &str = "paused-for";
const CRASH_FILE: &str = "last-crash.txt";
const SURVIVED_FILE: &str = "survived-crash.txt";
const STEADY_MARK: &str = "steady";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
   Asked,
   Unclean,
}

struct Session {
   home:   PathBuf,
   before: u32,
   reason: Option<Reason>,
}

static SESSION: OnceLock<Session> = OnceLock::new();

impl Session {
   fn open(home: &Path) -> Self {
      let asked = fs::remove_file(home.join(WISH_FILE)).is_ok();
      let before = read_streak(home);
      let (key, pause) = (current_key(), home.join(PAUSED_FILE));
      let paused_for = fs::read_to_string(&pause).ok();
      let reason = choose(asked, before, &key, paused_for.as_deref());
      match (reason, paused_for) {
         (None, Some(_)) => {
            log::info!("safe mode: Discord or Velacord changed, trying everything again");
            remove(&pause);
         },
         (Some(Reason::Unclean), paused_for) if paused_for.as_ref() != Some(&key) => {
            if let Err(err) = fs::write(&pause, &key) {
               log::warn!("safe mode: {PAUSED_FILE}: {err}");
            }
         },
         _ => {},
      }
      if let Some(reason) = reason {
         log::warn!("safe mode: {reason:?}, {before} bad sessions in a row");
         phoenix_runtime::turn_safe_mode(true);
      }
      let session = Self {
         home: home.to_owned(),
         before,
         reason,
      };
      session.count(Ended::Crashed, before);
      session
   }

   fn write(&self, starts: &str) {
      let file = self.home.join(STARTS_FILE);
      if let Err(err) = fs::create_dir_all(&self.home).and_then(|()| fs::write(file, starts)) {
         log::warn!("safe mode: {STARTS_FILE}: {err}");
      }
   }

   fn count(&self, ended: Ended, before: u32) {
      self.write(&match ended {
         Ended::Crashed => before.saturating_add(1).to_string(),
         Ended::Steady => format!("{before} {STEADY_MARK}"),
      });
   }

   fn watch(&self) {
      const STEADY: Duration = Duration::from_secs(60);
      const HEALTHY: Duration = Duration::from_mins(30);
      const POLL: Duration = Duration::from_secs(5);

      thread::sleep(STEADY);
      self.count(Ended::Steady, self.before);
      let mut streak = Streak::new(self.before, Instant::now() + HEALTHY);
      let mut window = Window::default();
      loop {
         thread::sleep(POLL);
         set_aside_in(&self.home);
         if !window.frozen && streak.forgets(Instant::now()) {
            self.count(Ended::Steady, streak.before);
         }
         let ended = match window.look(os::hung()) {
            Some(true) => {
               log::warn!("safe mode: no answer from Discord's window");
               Ended::Crashed
            },
            Some(false) => {
               log::info!("safe mode: Discord's window is back");
               Ended::Steady
            },
            None => continue,
         };
         self.count(ended, streak.before);
      }
   }

   fn restart_safely(&self) -> Result<(), &'static str> {
      let wish = self.home.join(WISH_FILE);
      fs::write(&wish, "").map_err(|err| {
         log::warn!("safe mode: {err}");
         "The restart without plugins didn't work. Try it once more."
      })?;
      crate::recovery::restart().map_err(|err| {
         remove(&wish);
         log::warn!("safe mode: the restart failed: {err}");
         "Couldn't restart without plugins. Close Discord and open it again."
      })
   }
}

#[derive(Clone, Copy)]
enum Ended {
   Crashed,
   Steady,
}

struct Streak {
   before:     u32,
   healthy_at: Option<Instant>,
}

impl Streak {
   const fn new(before: u32, healthy_at: Instant) -> Self {
      Self {
         before,
         healthy_at: Some(healthy_at),
      }
   }

   fn forgets(&mut self, now: Instant) -> bool {
      let is_healthy = self.healthy_at.take_if(|at| now >= *at).is_some();
      if is_healthy {
         self.before = 0;
      }
      is_healthy
   }
}

#[derive(Default)]
struct Window {
   missed: u32,
   frozen: bool,
}

impl Window {
   fn look(&mut self, hung: bool) -> Option<bool> {
      const HUNG_CHECKS: u32 = 2;
      self.missed = if hung { self.missed + 1 } else { 0 };
      let frozen = self.missed >= HUNG_CHECKS;
      (mem::replace(&mut self.frozen, frozen) != frozen).then_some(frozen)
   }
}

fn opened(home: &Path) -> &'static Session {
   SESSION.get_or_init(|| Session::open(home))
}

pub fn decide(home: &Path) {
   opened(home);
}

pub fn begin(home: &Path) {
   static WATCHES: Flag = Flag::off();
   let session = opened(home);
   if WATCHES.turn(true) {
      unsafe { atexit(note_good_end) };
      if let Err(err) = threads::spawn("velacord-safe-mode", || session.watch()) {
         log::warn!("safe mode: {err}");
      }
   }
}

fn choose(asked: bool, streak: u32, key: &str, paused_for: Option<&str>) -> Option<Reason> {
   const LIMIT: u32 = 2;
   if asked {
      return Some(Reason::Asked);
   }
   (streak >= LIMIT || paused_for == Some(key)).then_some(Reason::Unclean)
}

fn read_streak(home: &Path) -> u32 {
   let starts = home.join(STARTS_FILE);
   let text = fs::read_to_string(&starts).unwrap_or_default();
   let text = text.trim();
   let steady = text.strip_suffix(STEADY_MARK);
   let streak: u32 = steady.unwrap_or(text).trim().parse().unwrap_or(0);
   let changed = |file: &Path| fs::metadata(file).and_then(|about| about.modified()).ok();
   let crashed_later = steady
      .and_then(|_| changed(&home.join(CRASH_FILE)).zip(changed(&starts)))
      .is_some_and(|(crashed, written)| crashed > written);
   streak.saturating_add(crashed_later.into())
}

fn current_key() -> String {
   let discord = env::current_exe().and_then(fs::metadata).map(|about| {
      let changed = about.modified().ok();
      let changed = changed.and_then(|at| at.duration_since(UNIX_EPOCH).ok());
      let seconds = changed.unwrap_or_default().as_secs();
      format!("{} {seconds}", about.len())
   });
   let velacord = phoenix_runtime::update::VERSION;
   format!("{velacord} {}", discord.unwrap_or_default())
}

pub fn reason() -> Option<Reason> {
   SESSION.get()?.reason
}

#[must_use]
pub fn features_off() -> bool {
   reason() == Some(Reason::Unclean)
}

pub fn leave() {
   if let Some(session) = SESSION.get() {
      remove(&session.home.join(PAUSED_FILE));
      session.write("0");
   }
}

pub fn start_safely() {
   if let Some(session) = SESSION.get()
      && let Err(advice) = session.restart_safely()
   {
      phoenix_ui_desktop::toast(advice);
   }
}

fn remove(file: &Path) {
   if let Err(err) = fs::remove_file(file)
      && err.kind() != ErrorKind::NotFound
   {
      log::warn!("safe mode: {}: {err}", file.display());
   }
}

fn set_aside_in(home: &Path) {
   let crash = home.join(CRASH_FILE);
   if !crash.is_file() {
      return;
   }
   if let Err(err) = fs::rename(crash, home.join(SURVIVED_FILE)) {
      log::warn!("safe mode: {SURVIVED_FILE}: {err}");
      return;
   }
   log::info!(
      "safe mode: Discord kept running after a caught access violation, not counted as a crash"
   );
}

extern "C" fn note_good_end() {
   if let Some(session) = SESSION.get() {
      session.write("0");
   }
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

   fn home(name: &str) -> PathBuf {
      let home = env::temp_dir().join(format!("velacord-{name}-{}", std::process::id()));
      if home.exists() {
         fs::remove_dir_all(&home).unwrap();
      }
      fs::create_dir_all(&home).unwrap();
      home
   }

   fn write_at(file: &Path, text: &str, second: u64) {
      fs::write(file, text).unwrap();
      let file = fs::File::options().write(true).open(file).unwrap();
      let at = UNIX_EPOCH + Duration::from_secs(1_700_000_000 + second);
      file.set_modified(at).unwrap();
   }

   #[test]
   fn a_crash_adds_to_the_streak_only_after_a_steady_start() {
      let home = home("streak");
      assert_eq!(read_streak(&home), 0);
      for (starts, crashed_at, streak) in [
         ("4", 90, 4),
         ("0 steady", 10, 0),
         ("0 steady", 90, 1),
         ("3 steady", 90, 4),
         ("some steady", 90, 1),
         ("", 90, 0),
      ] {
         write_at(&home.join(STARTS_FILE), starts, 50);
         write_at(&home.join(CRASH_FILE), "", crashed_at);
         assert_eq!(read_streak(&home), streak, "{starts:?}, crash {crashed_at}");
      }
      fs::remove_dir_all(home).unwrap();
   }

   #[test]
   fn a_crash_discord_outlives_is_set_aside() {
      let home = home("outlived");
      write_at(&home.join(STARTS_FILE), "2 steady", 50);
      write_at(&home.join(CRASH_FILE), "read of 0x0", 90);
      assert_eq!(read_streak(&home), 3);
      set_aside_in(&home);
      set_aside_in(&home);
      assert_eq!(read_streak(&home), 2);
      let kept = fs::read_to_string(home.join(SURVIVED_FILE)).unwrap();
      assert_eq!(kept, "read of 0x0");
      fs::remove_dir_all(home).unwrap();
   }

   #[test]
   fn a_session_counts_as_crashed_until_it_is_steady() {
      let home = home("session");
      let starts = || fs::read_to_string(home.join(STARTS_FILE)).unwrap();
      write_at(&home.join(STARTS_FILE), "1", 50);
      write_at(&home.join(PAUSED_FILE), "another build", 50);
      let session = Session::open(&home);
      assert_eq!((session.before, session.reason), (1, None));
      assert_eq!(starts(), "2");
      assert!(!home.join(PAUSED_FILE).exists());
      session.count(Ended::Steady, 0);
      assert_eq!(starts(), "0 steady");
      fs::remove_dir_all(home).unwrap();
   }

   #[test]
   fn a_healthy_session_stays_forgiven_when_the_window_freezes_later() {
      let start = Instant::now();
      let healthy_at = start + Duration::from_mins(30);
      let mut streak = Streak::new(1, healthy_at);
      assert!(!streak.forgets(start));
      assert_eq!(streak.before, 1);
      assert!(streak.forgets(healthy_at));
      assert!(!streak.forgets(healthy_at));
      assert_eq!(streak.before, 0);

      let home = home("forgiven");
      let starts = || fs::read_to_string(home.join(STARTS_FILE)).unwrap();
      let session = Session::open(&home);
      session.count(Ended::Crashed, streak.before);
      assert_eq!(starts(), "1");
      session.count(Ended::Steady, streak.before);
      assert_eq!(starts(), "0 steady");
      fs::remove_dir_all(home).unwrap();
   }

   #[test]
   fn a_window_is_frozen_after_two_missed_checks_in_a_row() {
      let mut window = Window::default();
      let hung = [true, false, true, true, true, false, false];
      let news = hung.map(|hung| window.look(hung));
      assert_eq!(news, [
         None,
         None,
         None,
         Some(true),
         None,
         Some(false),
         None
      ]);
   }
}
