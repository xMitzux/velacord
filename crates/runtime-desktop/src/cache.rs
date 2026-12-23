use std::{
   collections::{
      HashMap,
      HashSet,
      VecDeque,
   },
   sync::mpsc,
   time::{
      Duration,
      Instant,
   },
};

pub struct BoundedCache<V> {
   entries: HashMap<u64, (u64, V)>,
   order:   VecDeque<u64>,
   limit:   usize,
   next:    u64,
}

impl<V> BoundedCache<V> {
   pub fn new(limit: usize) -> Self {
      Self {
         entries: HashMap::new(),
         order:   VecDeque::new(),
         limit:   limit.max(1),
         next:    0,
      }
   }

   pub fn keys(&self) -> Vec<u64> {
      self.entries.keys().copied().collect()
   }

   pub fn get(&self, key: u64) -> Option<&V> {
      self.entries.get(&key).map(|(_, value)| value)
   }

   pub fn contains_key(&self, key: u64) -> bool {
      self.entries.contains_key(&key)
   }

   pub fn revision(&self, key: u64) -> Option<u64> {
      self.entries.get(&key).map(|(revision, _)| *revision)
   }

   pub fn insert(&mut self, key: u64, value: V) -> Option<V> {
      self.next = self.next.wrapping_add(1);
      let revision = self.next;
      if let Some(entry) = self.entries.get_mut(&key) {
         return Some(std::mem::replace(entry, (revision, value)).1);
      }
      if self.entries.len() >= self.limit
         && let Some(oldest) = self.order.pop_front()
      {
         self.entries.remove(&oldest);
      }
      self.order.push_back(key);
      self.entries.insert(key, (revision, value));
      None
   }

   pub fn replace_at(&mut self, key: u64, revision: u64, value: V) -> Option<V> {
      let (current, old) = self.entries.get_mut(&key)?;
      if *current != revision {
         return None;
      }
      Some(std::mem::replace(old, value))
   }

   pub fn remove(&mut self, key: u64) -> Option<V> {
      let removed = self.entries.remove(&key);
      if removed.is_some() {
         self.order.retain(|entry| *entry != key);
      }
      removed.map(|(_, value)| value)
   }

   pub fn clear(&mut self) {
      self.entries.clear();
      self.order.clear();
   }

   pub fn change(&mut self, change: impl Fn(V) -> V) {
      self.entries = std::mem::take(&mut self.entries)
         .into_iter()
         .map(|(key, (_, value))| {
            self.next = self.next.wrapping_add(1);
            (key, (self.next, change(value)))
         })
         .collect();
   }

   pub fn keep(&mut self, wanted: &HashSet<u64>) {
      self.entries.retain(|key, _| wanted.contains(key));
      self.order.retain(|key| wanted.contains(key));
   }
}

#[derive(Default)]
pub struct Drawn(HashMap<u64, Instant>);

impl Drawn {
   const LATELY: Duration = Duration::from_millis(400);
   const MOST: usize = 8192;

   pub fn note(&mut self, id: u64, now: Instant) {
      if self.0.len() >= Self::MOST {
         self.0.retain(|_, at| now.saturating_duration_since(*at) <= Self::LATELY);
      }
      self.0.insert(id, now);
   }

   pub fn lately(&self, now: Instant) -> HashSet<u64> {
      self
         .0
         .iter()
         .filter(|&(_, at)| now.saturating_duration_since(*at) <= Self::LATELY)
         .map(|(id, _)| *id)
         .collect()
   }
}

pub fn batch(first: u64, rx: &mpsc::Receiver<u64>) -> Vec<u64> {
   const MAX_BATCH: usize = 256;
   let mut batch = vec![first];
   let mut seen = HashSet::from([first]);
   for _ in 1..MAX_BATCH {
      let Ok(id) = rx.try_recv() else { break };
      if seen.insert(id) {
         batch.push(id);
      }
   }
   batch
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn only_what_was_drawn_a_moment_ago_counts() {
      let mut drawn = Drawn::default();
      let start = Instant::now();
      drawn.note(1, start);
      drawn.note(2, start + Duration::from_millis(500));
      assert_eq!(drawn.lately(start + Duration::from_millis(600)), HashSet::from([2]));
      drawn.note(1, start + Duration::from_millis(600));
      assert_eq!(drawn.lately(start + Duration::from_millis(600)), HashSet::from([1, 2]));
   }

   #[test]
   fn changing_every_entry_makes_running_answers_too_late() {
      let mut cache = BoundedCache::new(3);
      cache.insert(1, 10);
      let revision = cache.revision(1).expect("known");
      cache.change(|value| value + 1);
      assert_eq!(cache.get(1), Some(&11));
      assert_eq!(cache.replace_at(1, revision, 0), None);
   }

   #[test]
   fn keeping_a_few_entries_forgets_the_others_and_their_order() {
      let mut cache = BoundedCache::new(3);
      for id in 1..=3 {
         cache.insert(id, id);
      }
      cache.keep(&HashSet::from([2]));
      cache.insert(4, 4);
      cache.insert(5, 5);
      assert_eq!([1, 2, 3, 4, 5].map(|id| cache.get(id).copied()), [None, Some(2), None, Some(4), Some(5)]);
      cache.insert(6, 6);
      assert_eq!(cache.get(2), None);
   }

   #[test]
   fn evicts_only_oldest_and_replacements_do_not_grow() {
      let mut cache = BoundedCache::new(3);
      for id in 1..=3 {
         cache.insert(id, id);
      }
      assert_eq!(cache.insert(2, 20), Some(2));
      cache.insert(4, 4);
      assert_eq!(cache.get(1), None);
      cache.remove(3);
      cache.insert(5, 5);
      cache.insert(6, 6);
      assert_eq!(cache.get(2), None);
      assert_eq!(cache.order.len(), 3);
   }

   #[test]
   fn replacement_eviction_and_clear_invalidate_revisions() {
      let mut cache = BoundedCache::new(1);
      cache.insert(1, 10);
      let first = cache.revision(1).unwrap();
      assert_eq!(cache.replace_at(1, first, 15), Some(10));
      cache.insert(1, 11);
      assert_eq!(cache.replace_at(1, first, 99), None);
      cache.insert(2, 20);
      assert_eq!(cache.revision(1), None);
      cache.clear();
      cache.insert(1, 12);
      assert_ne!(cache.revision(1), Some(first));
   }
}
