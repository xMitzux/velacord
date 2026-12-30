use std::{
   sync::Mutex,
   time::{
      Duration,
      Instant,
   },
};

use serde::Deserialize;

use crate::{
   rows,
   switches::locked,
};

struct Seen {
   id:    u64,
   since: Instant,
   json:  String,
}

static SEEN: Mutex<Option<Seen>> = Mutex::new(None);

impl Seen {
   fn is_fresh(&self, id: u64) -> bool {
      const FRESH: Duration = Duration::from_millis(500);
      self.id == id && self.since.elapsed() < FRESH
   }
}

pub(super) unsafe fn remember(message: *const u8, id: u64) {
   if locked(&SEEN).as_ref().is_some_and(|seen| seen.is_fresh(id)) {
      return;
   }
   if let Some(json) = unsafe { crate::message::json(message, id) } {
      *locked(&SEEN) = Some(Seen {
         id,
         since: Instant::now(),
         json,
      });
   }
}

pub fn message_of_menu(id: u64) -> Option<String> {
   let is_meant = |seen: &&Seen| seen.id == id;
   locked(&SEEN)
      .as_ref()
      .filter(is_meant)
      .map(|seen| seen.json.clone())
}

pub(super) fn json(id: u64, channel: u64) -> String {
   let drawn = || rows::json(id).map(|json| json.to_string());
   message_of_menu(id)
      .or_else(drawn)
      .unwrap_or_else(|| format!(r#"{{"id":"{id}","channel_id":"{channel}"}}"#))
}

pub(super) fn author(message: &str) -> Option<u64> {
   #[derive(Deserialize)]
   struct Message {
      author: Option<Author>,
   }

   #[derive(Deserialize)]
   struct Author {
      id: String,
   }

   let message: Message = serde_json::from_str(message).ok()?;
   message.author?.id.parse().ok()
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn an_unknown_message_is_told_by_its_ids() {
      let told = json(900_010, 7);
      assert_eq!(told, r#"{"id":"900010","channel_id":"7"}"#);
   }

   #[test]
   fn the_author_is_read_from_the_message() {
      assert_eq!(author(r#"{"id":"1","author":{"id":"42"}}"#), Some(42));
      for message in [r#"{"id":"1"}"#, r#"{"author":{"id":"x"}}"#, "nothing"] {
         assert_eq!(author(message), None);
      }
   }

   #[test]
   fn a_message_is_read_again_after_a_moment() {
      let seen = |since| {
         Seen {
            id: 5,
            since,
            json: String::new(),
         }
      };
      let now = Instant::now();
      assert!(seen(now).is_fresh(5));
      assert!(!seen(now).is_fresh(6));
      let before = now.checked_sub(Duration::from_secs(1)).expect("a time");
      assert!(!seen(before).is_fresh(5));
   }
}
