use std::sync::Mutex;

use crate::shared::held;

struct Line {
   text:       String,
   is_running: bool,
}

static LINE: Mutex<Option<Line>> = Mutex::new(None);

fn show(line: Option<Line>) {
   *held(&LINE) = line;
   crate::refresh_settings();
}

#[must_use]
pub struct Slot {
   result: Option<String>,
}

impl Slot {
   pub fn step(&self, step: impl Into<String>) {
      show(Some(Line {
         text:       step.into(),
         is_running: true,
      }));
   }

   pub fn finish(mut self, result: Option<String>) {
      self.result = result;
   }
}

impl Drop for Slot {
   fn drop(&mut self) {
      let result = self.result.take();
      show(result.map(|text| {
         Line {
            text,
            is_running: false,
         }
      }));
   }
}

pub fn begin(step: impl Into<String>) -> Option<Slot> {
   let mut line = held(&LINE);
   if line.as_ref().is_some_and(|line| line.is_running) {
      return None;
   }
   *line = Some(Line {
      text:       step.into(),
      is_running: true,
   });
   drop(line);
   crate::refresh_settings();
   Some(Slot { result: None })
}

#[must_use]
pub fn status() -> Option<String> {
   held(&LINE).as_ref().map(|line| line.text.clone())
}

#[must_use]
pub fn busy() -> bool {
   held(&LINE).as_ref().is_some_and(|line| line.is_running)
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn only_one_job_runs_at_a_time() {
      let slot = begin("first").unwrap();
      assert!(busy() && begin("second").is_none());
      slot.step("further");
      assert_eq!(status().as_deref(), Some("further"));
      slot.finish(Some("done".to_owned()));
      assert!(!busy());
      assert_eq!(status().as_deref(), Some("done"));
      drop(begin("third").unwrap());
      assert_eq!(status(), None);
   }
}
