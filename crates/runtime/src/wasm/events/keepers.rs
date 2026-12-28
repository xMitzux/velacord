use std::{
   collections::VecDeque,
   sync::{
      Mutex,
      Weak,
   },
};

use serde_json::Value as Json;

use crate::wasm::{
   entities::snowflake,
   lock,
   session::Session,
};

const MOST: usize = 512;

pub(super) static KEEPERS: Keepers<Session> = Keepers::new();

struct Asked<P: ?Sized> {
   message: u64,
   plugins: Vec<Weak<P>>,
}

impl<P: ?Sized> Asked<P> {
   fn is_kept(&self) -> bool {
      self.plugins.iter().any(|keeper| keeper.strong_count() > 0)
   }
}

pub(super) struct Keepers<P: ?Sized>(Mutex<VecDeque<Asked<P>>>);

impl<P: ?Sized> Keepers<P> {
   const fn new() -> Self {
      Self(Mutex::new(VecDeque::new()))
   }

   pub(super) fn ask(&self, message: u64, plugins: Vec<Weak<P>>) {
      let mut asked = lock(&self.0);
      asked.retain(|asked| asked.message != message);
      if asked.len() == MOST {
         asked.pop_front();
      }
      asked.push_back(Asked { message, plugins });
   }

   pub(super) fn declined(&self, message: u64, plugin: &Weak<P>) {
      let mut asked = lock(&self.0);
      let Some(asked) = asked.iter_mut().find(|asked| asked.message == message) else {
         return;
      };
      let at = asked
         .plugins
         .iter()
         .position(|keeper| keeper.ptr_eq(plugin));
      if let Some(at) = at {
         asked.plugins.swap_remove(at);
      }
   }

   pub(super) fn still_kept(&self, message: u64) -> bool {
      let asked = lock(&self.0);
      let asked = asked.iter().find(|asked| asked.message == message);
      asked.is_some_and(Asked::is_kept)
   }

   pub(super) fn others_keep(&self, message: u64, plugin: &Weak<P>) -> bool {
      let mut asked = lock(&self.0);
      let Some(asked) = asked.iter_mut().find(|asked| asked.message == message) else {
         return false;
      };
      let before = asked.plugins.len();
      asked.plugins.retain(|keeper| !keeper.ptr_eq(plugin));
      asked.plugins.len() < before && asked.is_kept()
   }
}

pub(super) fn deleted(name: &str, json: &Json) -> Option<u64> {
   let single = name == "MESSAGE_DELETE";
   single.then(|| json.get("id").and_then(snowflake)).flatten()
}

#[cfg(test)]
mod tests {
   use std::sync::Arc;

   use serde_json::json;

   use super::*;

   fn asked(plugins: &[&Arc<str>]) -> Keepers<str> {
      let keepers = Keepers::new();
      let plugins = plugins.iter().map(|plugin| Arc::downgrade(plugin));
      keepers.ask(1, plugins.collect());
      keepers
   }

   #[test]
   fn a_message_stays_until_the_last_plugin_lets_go() {
      let (vault, logger) = (Arc::from("vault"), Arc::from("logger"));
      let [vault_is, logger_is] = [&vault, &logger].map(Arc::downgrade);
      let keepers = asked(&[&vault, &logger]);
      assert!(keepers.still_kept(1));
      assert!(keepers.others_keep(1, &vault_is));
      assert!(keepers.still_kept(1));
      assert!(!keepers.others_keep(1, &logger_is));
      assert!(!keepers.still_kept(1));
   }

   #[test]
   fn only_a_plugin_that_keeps_a_message_has_to_wait_for_others() {
      let (logger, local) = (Arc::from("logger"), Arc::from("local delete"));
      let keepers = asked(&[&logger]);
      assert!(!keepers.others_keep(1, &Arc::downgrade(&local)));
      assert!(!keepers.others_keep(2, &Arc::downgrade(&logger)));
      assert!(keepers.still_kept(1));
   }

   #[test]
   fn a_plugin_that_declines_or_stops_keeps_nothing() {
      let (vault, logger) = (Arc::from("vault"), Arc::from("logger"));
      let vault_is = Arc::downgrade(&vault);
      let keepers = asked(&[&vault, &logger]);
      keepers.declined(1, &Arc::downgrade(&logger));
      assert!(keepers.still_kept(1));
      assert!(!keepers.others_keep(1, &vault_is));

      let keepers = asked(&[&vault, &logger]);
      drop(logger);
      assert!(!keepers.others_keep(1, &vault_is));
      assert!(!keepers.still_kept(1));
   }

   #[test]
   fn declining_once_leaves_the_other_hook_of_the_same_plugin() {
      let plugin = Arc::from("two hooks");
      let keepers = asked(&[&plugin, &plugin]);
      keepers.declined(1, &Arc::downgrade(&plugin));
      assert!(keepers.still_kept(1));
      keepers.declined(1, &Arc::downgrade(&plugin));
      assert!(!keepers.still_kept(1));
   }

   #[test]
   fn the_oldest_message_makes_room() {
      let plugin: Arc<str> = Arc::from("logger");
      let keepers = Keepers::new();
      for message in 0..=MOST as u64 {
         keepers.ask(message, vec![Arc::downgrade(&plugin)]);
      }
      assert!(!keepers.still_kept(0) && keepers.still_kept(1) && keepers.still_kept(MOST as u64));
   }

   #[test]
   fn only_a_single_delete_names_a_message() {
      let json = json!({ "id": "7", "channel_id": "9" });
      assert_eq!(deleted("MESSAGE_DELETE", &json), Some(7));
      assert_eq!(deleted("MESSAGE_DELETE_BULK", &json), None);
      assert_eq!(
         deleted("MESSAGE_DELETE", &json!({ "channel_id": "9" })),
         None
      );
   }
}
