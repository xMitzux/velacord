use std::mem;

use crate::{
   Trouble,
   app,
};

pub fn stay<T>(held: T) {
   mem::forget(held);
}

pub trait Hold<T> {
   fn hold(self) -> Result<(), Trouble>;
   fn needed(self, missing: &str) -> Result<(), String>;
   fn noted(self, missing: &str) -> Option<T>;
   fn offer(self, missing: &str) -> bool;
}

impl<T> Hold<T> for Result<T, Trouble> {
   fn hold(self) -> Result<(), Trouble> {
      self.map(stay)
   }

   fn needed(self, missing: &str) -> Result<(), String> {
      self
         .hold()
         .map_err(|why| format!("{missing}: {}", why.name()))
   }

   fn noted(self, missing: &str) -> Option<T> {
      let why = match self {
         Ok(held) => return Some(held),
         Err(why) => why,
      };
      let line = format!("{missing}: {}", why.name());
      match why {
         Trouble::OtherSystem => app::note(&line),
         _ => app::warn(&line),
      }
      None
   }

   fn offer(self, missing: &str) -> bool {
      self.noted(missing).map(stay).is_some()
   }
}
