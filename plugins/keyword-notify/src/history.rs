use std::collections::VecDeque;

use velacord_sdk::{
   FromJson,
   ToJson as _,
   Tree,
   app,
   store,
};

const MATCHES: &str = "history";
const SEEN: &str = "seen";
const MOST_MATCHES: usize = 50;
const SEEN_AT_MOST: usize = 2000;

#[derive(Clone, velacord_sdk::FromJson, velacord_sdk::ToJson)]
pub struct Match {
   pub at:      u64,
   pub keyword: String,
   pub text:    String,
   pub guild:   String,
   pub channel: String,
   pub message: String,
   pub place:   String,
   pub author:  String,
   pub snippet: String,
}

#[derive(Default)]
pub struct History {
   matches: Vec<Match>,
   seen:    VecDeque<u64>,
}

fn save(key: &str, json: &str) {
   if let Err(err) = store::write(key, json) {
      app::warn(&format!(
         "keyword-notify: {key} was not saved: {}",
         err.name()
      ));
   }
}

fn read<T: FromJson>(key: &str) -> Vec<T> {
   let Some(text) = store::read(key) else {
      return Vec::new();
   };
   Vec::parse(&text).unwrap_or_else(|| {
      app::warn(&format!(
         "keyword-notify: the saved {key} could not be read"
      ));
      Vec::new()
   })
}

impl History {
   pub fn load() -> Self {
      Self {
         matches: read(MATCHES),
         seen:    read::<Tree>(SEEN).iter().filter_map(Tree::as_id).collect(),
      }
   }

   pub fn matches(&self) -> &[Match] {
      &self.matches
   }

   pub fn has_seen(&self, message: u64) -> bool {
      self.seen.contains(&message)
   }

   pub fn mark_seen(&mut self, message: u64) {
      self.seen.push_back(message);
      if self.seen.len() > SEEN_AT_MOST {
         self.seen.pop_front();
      }
      let ids = self.seen.iter().map(u64::to_string).collect::<Vec<_>>();
      save(SEEN, &ids.to_json());
   }

   pub fn add(&mut self, found: Match) {
      let place = self.matches.partition_point(|known| known.at > found.at);
      self.matches.insert(place, found);
      self.matches.truncate(MOST_MATCHES);
      save(MATCHES, &self.matches.to_json());
   }

   pub fn clear(&mut self) {
      self.matches.clear();
      store::forget(MATCHES);
   }
}
