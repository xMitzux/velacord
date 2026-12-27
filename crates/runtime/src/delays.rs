use std::{
   collections::VecDeque,
   sync::{
      Mutex,
      PoisonError,
   },
   time::{
      Duration,
      SystemTime,
      UNIX_EPOCH,
   },
};

const KEPT: usize = 128;
const NOTICEABLE: Duration = Duration::from_millis(50);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
   Loading,
   Sending,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Delay {
   pub at:     u64,
   pub step:   Step,
   pub ms:     u32,
   pub plugin: String,
}

static RECENT: Mutex<VecDeque<Delay>> = Mutex::new(VecDeque::new());

pub(crate) fn note(step: Step, plugin: &str, took: Duration) {
   if took < NOTICEABLE {
      return;
   }
   let ms = u32::try_from(took.as_millis()).unwrap_or(u32::MAX);
   let at = SystemTime::now()
      .duration_since(UNIX_EPOCH)
      .map_or(0, |since| {
         u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
      });
   let mut recent = RECENT.lock().unwrap_or_else(PoisonError::into_inner);
   if recent.len() >= KEPT {
      recent.pop_front();
   }
   recent.push_back(Delay {
      at,
      step,
      ms,
      plugin: plugin.to_owned(),
   });
}

#[must_use]
pub fn recent() -> Vec<Delay> {
   RECENT
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .iter()
      .cloned()
      .collect()
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn only_noticeable_delays_are_kept_and_old_ones_go() {
      note(Step::Loading, "quick", Duration::from_millis(10));
      assert!(recent().iter().all(|delay| delay.plugin != "quick"));
      for ms in 0..200 {
         note(Step::Sending, "slow", Duration::from_millis(100 + ms));
      }
      let kept = recent();
      assert_eq!(kept.len(), KEPT);
      assert_eq!(kept.last().map(|delay| delay.ms), Some(299));
   }
}
