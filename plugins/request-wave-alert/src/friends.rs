use std::{
   cell::{
      Cell,
      RefCell,
   },
   collections::HashSet,
};

use velacord_sdk::Tree;

use crate::cache;

pub const EVENTS: [&str; 3] = [
   "RELATIONSHIP_ADD",
   "RELATIONSHIP_UPDATE",
   "RELATIONSHIP_REMOVE",
];

thread_local! {
   static FRIENDS: RefCell<HashSet<u64>> = RefCell::default();
   static LOADED: Cell<bool> = const { Cell::new(false) };
}

pub async fn load() {
   if let Some(found) = cache::friends().await {
      FRIENDS.set(found);
      LOADED.set(true);
   }
}

pub fn loaded() -> bool {
   LOADED.get()
}

pub fn is_friend(user: u64) -> bool {
   FRIENDS.with_borrow(|friends| friends.contains(&user))
}

pub fn handle(event: &str, json: &Tree) {
   let Some(user) = json.id("id").or_else(|| json.id("user_id")) else {
      return;
   };
   let kind = json.whole("type");
   FRIENDS.with_borrow_mut(|friends| {
      if event == "RELATIONSHIP_REMOVE" || kind.is_some_and(|kind| kind != cache::FRIEND) {
         friends.remove(&user);
      } else if kind == Some(cache::FRIEND) {
         friends.insert(user);
      }
   });
}
