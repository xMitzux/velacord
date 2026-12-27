use std::{
   collections::HashSet,
   hash::{
      BuildHasher as _,
      RandomState,
   },
   mem,
};

const GENERATION: usize = 1 << 13;

#[derive(Default)]
pub struct SeenUrls {
   hasher: RandomState,
   recent: HashSet<u64>,
   older:  HashSet<u64>,
}

impl SeenUrls {
   pub fn insert(&mut self, url: &str) {
      if self.recent.len() == GENERATION {
         mem::swap(&mut self.recent, &mut self.older);
         self.recent.clear();
      }
      let print = self.hasher.hash_one(url);
      self.recent.insert(print);
   }

   pub fn contains(&self, url: &str) -> bool {
      let print = self.hasher.hash_one(url);
      [&self.recent, &self.older]
         .iter()
         .any(|generation| generation.contains(&print))
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn keeps_at_least_one_full_generation() {
      let mut seen = SeenUrls::default();
      let url = |at: usize| format!("https://example.test/{at}");
      for at in 0..=GENERATION * 2 {
         seen.insert(&url(at));
      }
      assert!(!seen.contains(&url(0)));
      assert!(seen.contains(&url(GENERATION)));
      assert!(seen.contains(&url(GENERATION * 2)));
      assert!(!seen.contains(&url(GENERATION * 2 + 1)));
   }
}
