use std::{
   collections::{
      BTreeMap,
      HashMap,
      HashSet,
   },
   iter,
   mem,
   sync::mpsc::Receiver,
   time::{
      Duration,
      Instant,
   },
};

struct Kept<V> {
   place:    u64,
   revision: u64,
   value:    V,
}

pub struct BoundedCache<V> {
   kept:    HashMap<u64, Kept<V>>,
   by_age:  BTreeMap<u64, u64>,
   most:    usize,
   counter: u64,
}

impl<V> BoundedCache<V> {
   pub fn new(most: usize) -> Self {
      Self {
         kept:    HashMap::new(),
         by_age:  BTreeMap::new(),
         most:    most.max(1),
         counter: 0,
      }
   }

   const fn count(&mut self) -> u64 {
      self.counter += 1;
      self.counter
   }

   pub fn keys(&self) -> impl Iterator<Item = u64> {
      self.by_age.values().copied()
   }

   pub fn contains_key(&self, key: u64) -> bool {
      self.kept.contains_key(&key)
   }

   pub fn get(&self, key: u64) -> Option<&V> {
      self.kept.get(&key).map(|kept| &kept.value)
   }

   pub fn revision(&self, key: u64) -> Option<u64> {
      self.kept.get(&key).map(|kept| kept.revision)
   }

   pub fn renew(&mut self, key: u64) -> Option<&mut V> {
      let revision = self.count();
      let kept = self.kept.get_mut(&key)?;
      kept.revision = revision;
      Some(&mut kept.value)
   }

   pub fn unchanged(&mut self, key: u64, revision: u64) -> Option<&mut V> {
      let kept = self.kept.get_mut(&key)?;
      (kept.revision == revision).then_some(&mut kept.value)
   }

   pub fn insert(&mut self, key: u64, value: V) -> Option<V> {
      if let Some(before) = self.renew(key) {
         return Some(mem::replace(before, value));
      }
      while self.kept.len() >= self.most
         && let Some((_, oldest)) = self.by_age.pop_first()
      {
         self.kept.remove(&oldest);
      }
      let place = self.count();
      self.by_age.insert(place, key);
      self.kept.insert(key, Kept {
         place,
         revision: place,
         value,
      });
      None
   }

   pub fn remove(&mut self, key: u64) -> Option<V> {
      let gone = self.kept.remove(&key)?;
      self.by_age.remove(&gone.place);
      Some(gone.value)
   }

   pub fn clear(&mut self) {
      self.kept.clear();
      self.by_age.clear();
   }

   pub fn renew_all(&mut self, change: impl Fn(&mut V)) {
      let revision = self.count();
      for kept in self.kept.values_mut() {
         kept.revision = revision;
         change(&mut kept.value);
      }
   }
}

#[derive(Default)]
pub struct Drawn(HashMap<u64, Instant>);

impl Drawn {
   const LATELY: Duration = Duration::from_millis(400);
   const MOST: usize = 1024;

   pub fn note(&mut self, id: u64, now: Instant) {
      if self.0.len() >= Self::MOST {
         self.0.retain(|_, at| Self::is_lately(*at, now));
      }
      self.0.insert(id, now);
   }

   pub fn lately(&self, now: Instant) -> HashSet<u64> {
      let drawn = self.0.iter().filter(|(_, at)| Self::is_lately(**at, now));
      drawn.map(|(&id, _)| id).collect()
   }

   fn is_lately(at: Instant, now: Instant) -> bool {
      now.saturating_duration_since(at) <= Self::LATELY
   }
}

pub fn batch(first: u64, waiting: &Receiver<u64>) -> Vec<u64> {
   const MOST: usize = 256;

   let mut seen = HashSet::new();
   let ids = iter::once(first).chain(waiting.try_iter()).take(MOST);
   ids.filter(|&id| seen.insert(id)).collect()
}

#[cfg(test)]
mod tests {
   use std::sync::mpsc;

   use super::*;

   fn full(most: u64) -> BoundedCache<u64> {
      let mut cache = BoundedCache::new(usize::try_from(most).unwrap());
      for id in 1..=most {
         assert_eq!(cache.insert(id, id), None);
      }
      cache
   }

   fn values<const N: usize>(cache: &BoundedCache<u64>, ids: [u64; N]) -> [Option<u64>; N] {
      ids.map(|id| cache.get(id).copied())
   }

   #[test]
   fn a_batch_names_each_waiting_id_once_and_leaves_the_rest() {
      let (send, waiting) = mpsc::channel();
      for id in [2, 1, 3, 2].into_iter().chain(10..300) {
         send.send(id).unwrap();
      }
      let taken = batch(1, &waiting);
      assert_eq!(taken[..4], [1, 2, 3, 10]);
      assert_eq!(taken.len(), 254);
      assert_eq!(waiting.try_recv(), Ok(261));
   }

   #[test]
   fn only_what_was_drawn_a_moment_ago_counts() {
      let start = Instant::now();
      let after = |millis| start + Duration::from_millis(millis);
      let mut drawn = Drawn::default();
      drawn.note(1, start);
      drawn.note(2, after(500));
      assert_eq!(drawn.lately(after(400)), HashSet::from([1, 2]));
      assert_eq!(drawn.lately(after(600)), HashSet::from([2]));
      drawn.note(1, after(600));
      assert_eq!(drawn.lately(after(600)), HashSet::from([1, 2]));
   }

   #[test]
   fn what_was_drawn_long_ago_makes_room() {
      let start = Instant::now();
      let later = start + Duration::from_secs(1);
      let mut drawn = Drawn::default();
      for id in 0..1024 {
         drawn.note(id, start);
      }
      drawn.note(5000, later);
      assert_eq!(drawn.0.len(), 1);
   }

   #[test]
   fn the_oldest_goes_first_and_a_new_value_keeps_its_age() {
      let mut cache = full(3);
      assert_eq!(cache.insert(2, 20), Some(2));
      cache.insert(4, 4);
      assert_eq!(values(&cache, [1, 2, 3, 4]), [
         None,
         Some(20),
         Some(3),
         Some(4)
      ]);
      assert_eq!(cache.remove(3), Some(3));
      cache.insert(5, 5);
      cache.insert(6, 6);
      assert_eq!(values(&cache, [2, 4, 5, 6]), [
         None,
         Some(4),
         Some(5),
         Some(6)
      ]);
      assert_eq!(cache.keys().collect::<Vec<_>>(), [4, 5, 6]);
   }

   #[test]
   fn an_old_answer_does_not_replace_a_newer_value() {
      let mut cache = full(2);
      let asked = cache.revision(1).unwrap();
      *cache.unchanged(1, asked).unwrap() = 10;
      assert_eq!(cache.get(1), Some(&10));
      cache.insert(1, 11);
      assert_eq!(cache.unchanged(1, asked), None);
      let asked = cache.revision(1).unwrap();
      assert_eq!(cache.renew(1), Some(&mut 11));
      assert_eq!(cache.unchanged(1, asked), None);
      assert_eq!(cache.renew(9), None);
   }

   #[test]
   fn all_values_change_at_once() {
      let mut cache = full(2);
      let asked = cache.revision(1).unwrap();
      cache.renew_all(|value| *value += 1);
      assert_eq!(values(&cache, [1, 2]), [Some(2), Some(3)]);
      assert_eq!(cache.unchanged(1, asked), None);
   }

   #[test]
   fn an_emptied_cache_never_gives_the_same_revision_twice() {
      let mut cache = full(1);
      let asked = cache.revision(1);
      cache.clear();
      assert!(!cache.contains_key(1));
      assert_eq!(cache.keys().count(), 0);
      cache.insert(1, 1);
      assert_ne!(cache.revision(1), asked);
   }
}
