mod attach;
#[cfg(unix)] mod bundle;
#[cfg(windows)]
#[path = "../../inject/src/channel.rs"]
mod channel;
#[cfg(windows)] mod crash;
#[cfg(windows)] mod home_folder;
mod journal;
mod place;
#[cfg(windows)] mod start_times;
#[cfg(not(target_os = "macos"))] mod zone;

use std::{
   any::Any,
   env,
   fmt::Display,
   panic::{
      self,
      AssertUnwindSafe,
   },
   thread,
   time::Instant,
};

use phoenix_runtime_desktop as desktop;

const GATE_ONLY: &str = "VELACORD_GATE_ONLY";

fn begin() {
   journal::open();
   #[cfg(not(target_os = "macos"))]
   zone::settle();
   let home = place::home();
   #[cfg(windows)]
   crash::watch(&home);

   if env::var_os(GATE_ONLY).is_some() {
      if guarded("let you past the access gate", || {
         desktop::only_lift_gate(&home)
      })
      .is_some()
      {
         log::info!("{GATE_ONLY} is there, so this start only opens the access gate");
      }
      return;
   }

   #[cfg(windows)]
   start_times::loaded();
   let before = Instant::now();
   guarded("hook Discord", || desktop::prepare(&home));
   let took = before.elapsed();
   log::info!("Discord is hooked after {took:?}");
   #[cfg(windows)]
   start_times::hooked(took);

   let rest = thread::Builder::new().name("velacord-init".into());
   if let Err(err) = rest.spawn(finish) {
      log::error!("phoenix did not start: no thread to start on: {err}");
   }
}

fn finish() {
   #[cfg(unix)]
   let bundled = bundle::plugins();
   #[cfg(windows)]
   let bundled = Vec::new();
   let Some(running) = guarded("start", || desktop::start(place::home(), bundled)) else {
      log::error!("Discord didn't come up");
      return;
   };
   #[cfg(windows)]
   {
      start_times::record(running.plugins.len());
      if !running.plugins.is_empty() {
         place::clean_up();
      }
   }
   let build = running
      .build
      .map_or("build ID missing".to_owned(), |id| id.to_string());
   log::info!(
      "Discord {} ({build}) is up, plugins are: {:?}",
      running.target,
      running.plugins
   );
}

fn guarded<T, E: Display>(goal: &str, work: impl FnOnce() -> Result<T, E>) -> Option<T> {
   let problem = match panic::catch_unwind(AssertUnwindSafe(work)) {
      Ok(Ok(done)) => return Some(done),
      Ok(Err(err)) => err.to_string(),
      Err(thrown) => format!("panicked: {}", words(thrown.as_ref())),
   };
   log::error!("Discord can't {goal}: {problem}");
   None
}

fn words(thrown: &(dyn Any + Send)) -> &str {
   thrown
      .downcast_ref::<String>()
      .map(String::as_str)
      .or_else(|| thrown.downcast_ref::<&str>().copied())
      .unwrap_or("without a message")
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn a_step_that_fails_or_panics_does_not_stop_discord() {
      assert_eq!(guarded("count", || Ok::<_, String>(3)), Some(3));
      assert_eq!(guarded("count", || Err::<u8, _>("no numbers")), None);
      assert_eq!(
         guarded("count", || -> Result<u8, String> { panic!("lost {}", 4) }),
         None
      );
   }

   #[test]
   fn a_panic_keeps_its_words() {
      let said = |work: fn()| words(panic::catch_unwind(work).unwrap_err().as_ref()).to_owned();
      assert_eq!(said(|| panic!("plain")), "plain");
      assert_eq!(said(|| panic!("lost {}", 4)), "lost 4");
      assert_eq!(said(|| panic::panic_any(7)), "without a message");
   }
}
