use std::{
   env,
   ffi::c_void,
   fs,
   sync::OnceLock,
   time::{
      Duration,
      SystemTime,
      UNIX_EPOCH,
   },
};

const FILE: &str = "start-times.txt";
const KEPT: usize = 20;
const LAUNCHED_AT: &str = "VELACORD_LAUNCHED_AT";
const LAUNCHER_AT_MOST: Duration = Duration::from_mins(2);

static LOADED: OnceLock<SystemTime> = OnceLock::new();
static HOOKED: OnceLock<Duration> = OnceLock::new();

pub fn loaded() {
   LOADED.get_or_init(SystemTime::now);
}

pub fn hooked(took: Duration) {
   HOOKED.get_or_init(|| took);
}

pub fn record(plugins: usize) {
   let now = SystemTime::now();
   let Some(created) = created() else {
      log::warn!("start times: Windows does not say when Discord started");
      return;
   };
   let launcher = launched()
      .and_then(|launched| created.duration_since(launched).ok())
      .filter(|took| *took < LAUNCHER_AT_MOST)
      .map_or("-".to_owned(), seconds);
   let since_created = |then: SystemTime| then.duration_since(created).ok();
   let or_unknown = |took: Option<Duration>| took.map_or("?".to_owned(), seconds);
   let line = format!(
      "{} launcher {launcher} | discord to velacord {} | hooking {} | ready {} | {plugins} plugins",
      now.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs(),
      or_unknown(LOADED.get().copied().and_then(since_created)),
      or_unknown(HOOKED.get().copied()),
      or_unknown(since_created(now)),
   );
   log::info!("start times: {line}");

   let file = crate::place::home().join(FILE);
   let earlier = fs::read_to_string(&file).unwrap_or_default();
   if let Err(err) = fs::write(&file, with(&earlier, &line)) {
      log::warn!("start times: {}: {err}", file.display());
   }
}

fn with(earlier: &str, line: &str) -> String {
   let lines: Vec<&str> = earlier.lines().chain([line]).collect();
   let mut text = lines[lines.len().saturating_sub(KEPT)..].join("\n");
   text.push('\n');
   text
}

fn seconds(took: Duration) -> String {
   format!("{:.1}s", took.as_secs_f64())
}

fn launched() -> Option<SystemTime> {
   let millis = env::var(LAUNCHED_AT).ok()?.parse().ok()?;
   UNIX_EPOCH.checked_add(Duration::from_millis(millis))
}

fn created() -> Option<SystemTime> {
   const TICKS_BEFORE_1970: u64 = 116_444_736_000_000_000;

   #[link(name = "kernel32")]
   unsafe extern "system" {
      safe fn GetCurrentProcess() -> *mut c_void;
      fn GetProcessTimes(
         process: *mut c_void,
         created: *mut u64,
         exited: *mut u64,
         kernel: *mut u64,
         user: *mut u64,
      ) -> i32;
   }

   let [mut created, mut exited, mut kernel, mut user] = [0; 4];
   let known = unsafe {
      GetProcessTimes(
         GetCurrentProcess(),
         &raw mut created,
         &raw mut exited,
         &raw mut kernel,
         &raw mut user,
      )
   };
   if known == 0 {
      return None;
   }
   let ticks = created.checked_sub(TICKS_BEFORE_1970)?;
   UNIX_EPOCH.checked_add(Duration::from_nanos(ticks.checked_mul(100)?))
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn only_the_last_starts_are_kept() {
      let earlier: String = (0..30).map(|number| format!("{number}\n")).collect();
      let text = with(&earlier, "new");
      assert_eq!(text.lines().count(), KEPT);
      assert!(text.starts_with("11\n") && text.ends_with("29\nnew\n"));
      assert_eq!(with("", "new"), "new\n");
   }

   #[test]
   fn this_process_started_a_moment_ago() {
      let age = SystemTime::now()
         .duration_since(created().unwrap())
         .unwrap();
      assert!(age < Duration::from_hours(1), "{age:?}");
      assert_eq!(seconds(Duration::from_millis(1260)), "1.3s");
   }
}
