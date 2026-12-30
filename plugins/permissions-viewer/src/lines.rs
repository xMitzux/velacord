use std::collections::HashMap;

pub const FRESH_FOR: u64 = 30 * 1000;
const MOST: usize = 256;

pub type Key = (u64, u64);

struct Line {
   text: String,
   at:   u64,
}

#[derive(Default)]
pub struct Lines {
   known:   HashMap<Key, Line>,
   waiting: Vec<Key>,
   loading: Vec<Key>,
}

impl Lines {
   pub fn text(&self, key: Key) -> Option<String> {
      self
         .known
         .get(&key)
         .map(|line| line.text.clone())
         .filter(|text| !text.is_empty())
   }

   pub fn wants(&mut self, key: Key, now: u64) -> bool {
      let fresh = self
         .known
         .get(&key)
         .is_some_and(|line| now.saturating_sub(line.at) < FRESH_FOR);
      if fresh || self.waiting.contains(&key) || self.loading.contains(&key) {
         return false;
      }
      self.waiting.push(key);
      true
   }

   pub fn next_channel(&mut self, user: u64) -> Option<u64> {
      let at = self
         .waiting
         .iter()
         .position(|(_, waiting)| *waiting == user)?;
      let key = self.waiting.remove(at);
      self.loading.push(key);
      Some(key.0)
   }

   pub fn finish(&mut self, key: Key, text: Option<String>, now: u64) -> bool {
      self.loading.retain(|loading| *loading != key);
      let old = self.known.remove(&key).map(|line| line.text);
      let changed = text.is_some() && text != old;
      while self.known.len() >= MOST {
         let oldest = self
            .known
            .iter()
            .min_by_key(|(_, line)| line.at)
            .map(|(key, _)| *key);
         let Some(oldest) = oldest else {
            break;
         };
         self.known.remove(&oldest);
      }
      self.known.insert(key, Line {
         text: text.or(old).unwrap_or_default(),
         at:   now,
      });
      changed
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   const HERE: Key = (1, 50);

   #[test]
   fn a_line_is_loaded_once_and_again_when_it_is_old() {
      let mut lines = Lines::default();
      assert!(lines.wants(HERE, 1000) && !lines.wants(HERE, 1000));
      assert_eq!(
         (lines.next_channel(50), lines.next_channel(51)),
         (Some(1), None)
      );
      assert!(lines.next_channel(50).is_none() && !lines.wants(HERE, 1500));
      assert!(lines.finish(HERE, Some("Mod".to_owned()), 2000));
      assert_eq!(lines.next_channel(50), None);
      assert_eq!(lines.text(HERE).as_deref(), Some("Mod"));
      assert!(!lines.wants(HERE, 2000 + FRESH_FOR - 1) && lines.wants(HERE, 2000 + FRESH_FOR));
      assert_eq!(lines.text(HERE).as_deref(), Some("Mod"));
   }

   #[test]
   fn a_failed_try_keeps_the_old_line_and_waits_too() {
      let mut lines = Lines::default();
      assert!(lines.wants(HERE, 0) && lines.next_channel(50) == Some(1));
      assert!(!lines.finish(HERE, None, 0));
      assert_eq!(lines.text(HERE), None);
      assert!(!lines.wants(HERE, FRESH_FOR - 1));
      assert!(lines.finish(HERE, Some("Mod".to_owned()), FRESH_FOR));
      assert!(!lines.finish(HERE, None, 2 * FRESH_FOR));
      assert_eq!(lines.text(HERE).as_deref(), Some("Mod"));
      assert!(!lines.finish(HERE, Some("Mod".to_owned()), 3 * FRESH_FOR));
   }

   #[test]
   fn a_switch_of_the_channel_loses_nobody() {
      let mut lines = Lines::default();
      assert!(lines.wants((1, 50), 0) && lines.wants((2, 50), 0));
      assert_eq!(
         (lines.next_channel(50), lines.next_channel(50)),
         (Some(1), Some(2))
      );
      lines.finish((1, 50), None, 0);
      lines.finish((2, 50), None, 0);
      assert!(lines.wants((1, 50), FRESH_FOR) && lines.wants((2, 50), FRESH_FOR));
   }

   #[test]
   fn only_the_newest_lines_are_kept() {
      let mut lines = Lines::default();
      for user in 0..MOST as u64 + 5 {
         lines.finish((1, user), Some("x".to_owned()), user);
      }
      assert_eq!(lines.known.len(), MOST);
      assert!(lines.text((1, 4)).is_none() && lines.text((1, 5)).is_some());
   }
}
