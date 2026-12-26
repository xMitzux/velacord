use std::{
   thread,
   time::{
      Duration,
      Instant,
   },
};

use crate::system;

const FIRST_LOOK: Duration = Duration::from_secs(5);
const LOOK: Duration = Duration::from_secs(30);
const STARTED: Duration = Duration::from_secs(30);
const PAUSE: Duration = Duration::from_secs(5);
const UNUSED: Duration = Duration::from_mins(1);
const AGAIN: Duration = Duration::from_mins(5);
const GROWN_MB: u32 = 48;
const NEARLY_FULL: u32 = 90;

#[derive(Clone, Copy)]
struct Rested {
   ago:     Duration,
   left_mb: u32,
}

fn due(running: Duration, unused: Duration, used_mb: u32, load: u32, last: Option<Rested>) -> bool {
   match last {
      None => running >= STARTED && unused >= PAUSE,
      Some(last) => {
         last.ago >= AGAIN
            && unused >= UNUSED
            && load < NEARLY_FULL
            && used_mb >= last.left_mb.saturating_add(GROWN_MB)
      },
   }
}

fn unused(other_app_since: &mut Option<Instant>) -> Duration {
   let away = if system::window_focused().unwrap_or(true) {
      *other_app_since = None;
      Duration::ZERO
   } else {
      other_app_since.get_or_insert_with(Instant::now).elapsed()
   };
   away.max(Duration::from_millis(system::idle_ms().unwrap_or(0).into()))
}

fn watch() {
   let started = Instant::now();
   let mut other_app_since = None;
   let mut last: Option<(Instant, u32)> = None;
   loop {
      thread::sleep(if last.is_none() { FIRST_LOOK } else { LOOK });
      let unused = unused(&mut other_app_since);
      if !crate::config::load().low_memory {
         continue;
      }
      let (Some(used), Some(load)) = (system::own_memory_mb(), system::memory_load()) else {
         continue;
      };
      let rested = last.map(|(at, left_mb)| {
         Rested {
            ago: at.elapsed(),
            left_mb,
         }
      });
      if !due(started.elapsed(), unused, used, load, rested) {
         continue;
      }
      if let Err(err) = system::trim_memory() {
         log::warn!("memory: {err:?}");
      }
      thread::sleep(Duration::from_secs(1));
      let left = system::own_memory_mb().unwrap_or(used);
      log::info!("memory: {used} MB -> {left} MB");
      last = Some((Instant::now(), left));
   }
}

pub fn start() {
   if let Err(err) = thread::Builder::new()
      .name("velacord-memory".to_owned())
      .spawn(watch)
   {
      log::warn!("memory: could not start: {err}");
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   const HOUR: Duration = Duration::from_hours(1);

   fn rested(minutes: u64, left_mb: u32) -> Option<Rested> {
      Some(Rested {
         ago: Duration::from_mins(minutes),
         left_mb,
      })
   }

   #[test]
   fn rests_once_after_the_start_in_a_short_pause() {
      let secs = Duration::from_secs;
      assert!(!due(secs(20), secs(60), 300, 50, None));
      assert!(!due(secs(40), secs(1), 300, 50, None));
      assert!(due(secs(40), secs(6), 300, 50, None));
      assert!(due(secs(40), secs(6), 300, 97, None), "the first time always helps");
   }

   #[test]
   fn rests_again_only_when_unused_and_grown() {
      let mins = Duration::from_mins;
      assert!(due(HOUR, mins(2), 200, 50, rested(6, 110)));
      assert!(due(HOUR, mins(2), 111, 50, rested(6, 52)), "a call with a stream");
      assert!(!due(HOUR, mins(2), 80, 50, rested(6, 53)), "what comes back by itself");
      assert!(!due(HOUR, mins(2), 150, 50, rested(6, 110)), "barely grown");
      assert!(!due(HOUR, Duration::from_secs(50), 200, 50, rested(6, 110)), "still in use");
      assert!(!due(HOUR, mins(2), 200, 50, rested(4, 110)), "too soon");
   }

   #[test]
   fn a_nearly_full_pc_is_left_to_windows() {
      assert!(!due(HOUR, HOUR, 300, 90, rested(60, 110)));
   }
}
