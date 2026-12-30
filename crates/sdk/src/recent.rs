use std::{
   borrow::Borrow,
   collections::HashMap,
   hash::Hash,
   mem,
};

pub struct Recent<T, K = u64> {
   half:  usize,
   young: HashMap<K, T>,
   older: HashMap<K, T>,
}

impl<T, K> Recent<T, K> {
   #[must_use]
   pub fn new(most: usize) -> Self {
      Self::at_least(most.div_ceil(2))
   }

   #[must_use]
   pub fn at_least(newest: usize) -> Self {
      Self {
         half:  newest.max(1),
         young: HashMap::new(),
         older: HashMap::new(),
      }
   }

   pub fn clear(&mut self) {
      self.young = HashMap::new();
      self.older = HashMap::new();
   }
}

impl<T> Recent<T> {
   #[must_use]
   pub fn get(&self, id: u64) -> Option<&T> {
      self.find(&id)
   }

   #[must_use]
   pub fn has(&self, id: u64) -> bool {
      self.find(&id).is_some()
   }

   pub fn forget(&mut self, id: u64) -> Option<T> {
      self.take(&id)
   }
}

impl<T, K: Hash + Eq> Recent<T, K> {
   #[must_use]
   pub fn find<Q: Hash + Eq + ?Sized>(&self, key: &Q) -> Option<&T>
   where
      K: Borrow<Q>,
   {
      self.young.get(key).or_else(|| self.older.get(key))
   }

   pub fn change<Q: Hash + Eq + ?Sized>(&mut self, key: &Q) -> Option<&mut T>
   where
      K: Borrow<Q>,
   {
      self.young.get_mut(key).or_else(|| self.older.get_mut(key))
   }

   pub fn keep(&mut self, key: K, value: T) {
      if self.young.len() >= self.half && !self.young.contains_key(&key) {
         self.older = mem::take(&mut self.young);
      }
      self.young.insert(key, value);
   }

   pub fn take<Q: Hash + Eq + ?Sized>(&mut self, key: &Q) -> Option<T>
   where
      K: Borrow<Q>,
   {
      let older = self.older.remove(key);
      self.young.remove(key).or(older)
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn the_newest_stay_and_the_oldest_go() {
      let mut recent = Recent::new(4);
      for id in 1..=5 {
         recent.keep(id, id * 10);
      }
      assert_eq!(recent.get(5), Some(&50));
      assert_eq!(recent.get(3), Some(&30));
      assert_eq!(recent.get(1), None);
      assert!(recent.young.len() + recent.older.len() <= 4);
   }

   #[test]
   fn the_promised_number_is_always_there() {
      let mut recent = Recent::at_least(3);
      for id in 1..=20_u64 {
         recent.keep(id, ());
         assert!((id.saturating_sub(2).max(1)..=id).all(|id| recent.has(id)));
      }
      recent.clear();
      assert!(!recent.has(20));
   }

   #[test]
   fn words_work_as_keys_and_values_can_change() {
      let mut recent = Recent::<u32, String>::new(2);
      recent.keep("a".into(), 1);
      recent.keep("b".into(), 2);
      *recent.change("a").unwrap() += 10;
      assert_eq!(recent.find("a"), Some(&11));
      assert_eq!(recent.take("a"), Some(11));
      assert_eq!(recent.find("a"), None);
   }

   #[test]
   fn a_new_value_wins_and_forgetting_is_complete() {
      let mut recent = Recent::new(2);
      recent.keep(1, "old");
      recent.keep(2, "other");
      recent.keep(1, "new");
      assert_eq!(recent.get(1), Some(&"new"));
      recent.forget(1);
      assert_eq!(recent.get(1), None);
   }
}
