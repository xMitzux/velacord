use std::collections::HashSet;

use velacord_sdk::{
   Tree,
   names,
};

pub const EVENTS: [&str; 3] = [
   "RELATIONSHIP_ADD",
   "RELATIONSHIP_UPDATE",
   "RELATIONSHIP_REMOVE",
];

velacord_sdk::memory! {
   FRIENDS: HashSet<u64>;
   LOADED: Cell<bool>;
}

pub async fn load() {
   if let Some(found) = names::friends().await {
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
      if event == "RELATIONSHIP_REMOVE" || kind.is_some_and(|kind| kind != names::FRIEND) {
         friends.remove(&user);
      } else if kind == Some(names::FRIEND) {
         friends.insert(user);
      }
   });
}
