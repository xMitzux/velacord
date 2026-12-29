use std::collections::BTreeSet;

use velacord_sdk::{
   FromJson as _,
   ToJson as _,
   Tree,
};

const BLOCKED: i64 = 2;

#[derive(Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Saved {
   #[json(usual)]
   blocked: Vec<String>,
   #[json(usual)]
   ignored: Vec<String>,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct People {
   blocked: BTreeSet<u64>,
   ignored: BTreeSet<u64>,
}

fn numbers(ids: &[String]) -> BTreeSet<u64> {
   ids.iter().filter_map(|id| id.parse().ok()).collect()
}

fn texts(ids: &BTreeSet<u64>) -> Vec<String> {
   ids.iter().map(u64::to_string).collect()
}

fn person_in(relationship: &Tree) -> Option<u64> {
   relationship
      .at("id")
      .or_else(|| relationship.at("user_id"))?
      .as_id()
}

fn marked_ignored(relationship: &Tree) -> Option<bool> {
   relationship.truth("user_ignored")
}

fn put(set: &mut BTreeSet<u64>, user: u64, inside: bool) {
   if inside {
      set.insert(user);
   } else {
      set.remove(&user);
   }
}

impl People {
   pub fn from_saved(text: &str) -> Option<Self> {
      let saved = Saved::parse(text)?;
      Some(Self {
         blocked: numbers(&saved.blocked),
         ignored: numbers(&saved.ignored),
      })
   }

   pub fn to_saved(&self) -> String {
      let saved = Saved {
         blocked: texts(&self.blocked),
         ignored: texts(&self.ignored),
      };
      saved.to_json()
   }

   pub fn from_list(relationships: &Tree) -> Self {
      let mut people = Self::default();
      for relationship in relationships.items() {
         people.changed(&relationship);
      }
      people
   }

   pub fn changed(&mut self, relationship: &Tree) {
      let Some(user) = person_in(relationship) else {
         return;
      };
      if let Some(kind) = relationship.whole("type") {
         put(&mut self.blocked, user, kind == BLOCKED);
      }
      if let Some(ignored) = marked_ignored(relationship) {
         put(&mut self.ignored, user, ignored);
      }
   }

   pub fn removed(&mut self, relationship: &Tree) {
      let Some(user) = person_in(relationship) else {
         return;
      };
      self.blocked.remove(&user);
      let still_ignored = marked_ignored(relationship).unwrap_or(false);
      put(&mut self.ignored, user, still_ignored);
   }

   pub fn hidden(&self, with_ignored: bool) -> BTreeSet<u64> {
      if with_ignored {
         self.blocked.union(&self.ignored).copied().collect()
      } else {
         self.blocked.clone()
      }
   }
}
