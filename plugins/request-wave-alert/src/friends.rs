#![allow(dead_code)]

use std::{
   cell::{
      Cell,
      RefCell,
   },
   collections::HashSet,
};

use crate::{
   cache,
   velacord::plugin::json::Value,
};

pub const EVENTS: [&str; 3] = ["RELATIONSHIP_ADD", "RELATIONSHIP_UPDATE", "RELATIONSHIP_REMOVE"];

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

pub fn handle(event: &str, json: &Value) {
   let Some(user) = json.get("id").and_then(|id| id.unsigned()).or_else(|| json.get("user_id").and_then(|id| id.unsigned())) else {
      return;
   };
   let kind = json.get("type").and_then(|kind| kind.integer());
   FRIENDS.with_borrow_mut(|friends| {
      if event == "RELATIONSHIP_REMOVE" || kind.is_some_and(|kind| kind != cache::FRIEND) {
         friends.remove(&user);
      } else if kind == Some(cache::FRIEND) {
         friends.insert(user);
      }
   });
}
