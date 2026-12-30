use std::collections::BTreeSet;

use velacord_sdk::{
   Hold,
   Tree,
   app,
   data::Kind,
   events,
   events::{
      Event,
      Heard,
      Only,
   },
   menus,
   menus::{
      Choice,
      On,
      Row,
   },
   screen,
   store,
};

const PICKED_KEY: &str = "picked";

velacord_sdk::options! {
   users = line,
      "People to silence (user IDs)",
      "User IDs separated by commas. Their messages still show, they just can't ping you. DMs from them still count as unread. You can also right-click someone and pick Silence pings";
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Message,
   Menu,
}

#[derive(Default)]
struct State {
   picked: BTreeSet<u64>,
}

velacord_sdk::memory! {
   STATE: State;
}

fn ids_in(text: &str) -> BTreeSet<u64> {
   text
      .split(|letter: char| letter == ',' || letter.is_whitespace())
      .filter_map(|part| part.trim().parse::<u64>().ok())
      .collect()
}

fn load_picked() -> BTreeSet<u64> {
   store::load::<Tree>(PICKED_KEY)
      .map(|list| {
         list
            .items()
            .iter()
            .filter_map(|item| {
               item
                  .as_text()
                  .and_then(|id| id.parse().ok())
                  .or_else(|| item.as_id())
            })
            .collect()
      })
      .unwrap_or_default()
}

fn save_picked(picked: &BTreeSet<u64>) {
   let list = picked
      .iter()
      .map(|id| format!("\"{id}\""))
      .collect::<Vec<_>>()
      .join(",");
   if let Err(err) = store::write(PICKED_KEY, &format!("[{list}]")) {
      app::warn(&format!("silence-users: saving failed: {err:?}"));
      screen::toast("Couldn't save who you silenced");
   }
}

fn silenced(user: u64) -> bool {
   ids_in(&Options::load().users).contains(&user)
      || STATE.with_borrow(|state| state.picked.contains(&user))
}

fn who_wrote(message: &Tree) -> Option<u64> {
   let id = message.at("author")?.at("id")?;
   id.as_text()
      .and_then(|id| id.parse().ok())
      .or_else(|| id.as_id())
}

fn has_pings(message: &Tree) -> bool {
   let listed = |key: &str| {
      message
         .field(key)
         .is_some_and(|list| list.sort() == Kind::List && !list.items().is_empty())
   };
   listed("mentions") || listed("mention_roles") || message.truth("mention_everyone") == Some(true)
}

fn silence(message: &Tree) -> bool {
   let Some(author) = who_wrote(message) else {
      return false;
   };
   if Some(author) == app::me() || !silenced(author) || !has_pings(message) {
      return false;
   }
   message.change("mentions", "[]");
   message.change("mention_roles", "[]");
   message.change("mention_everyone", "false");
   true
}

fn row_for_menu() -> Row {
   Row::new("Silence pings", "BellSlash")
      .asking()
      .with(vec![Choice::new("Silence their pings")])
}

struct SilenceUsers;

#[velacord_sdk::plugin(
   options: Options,
   tags: Hook,
   description: "Stops people you pick from pinging you, while their messages still show as normal",
   warning: "Saves the IDs of the people you silence with a right click on this PC. Nothing is sent anywhere",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for SilenceUsers {
   async fn start() -> Result<(), String> {
      let all = Only::ALL;
      events::listen_first(Hook::Message, Event::MessageCreate, all).needed("no message events")?;
      events::listen_first(Hook::Message, Event::MessageUpdate, all).needed("no message events")?;
      menus::add(Hook::Menu, On::Person, &row_for_menu()).offer("the menu stays without its row");
      let picked = load_picked();
      STATE.with_borrow_mut(|state| {
         state.picked = picked;
      });
      Ok(())
   }

   fn passes(_tag: Hook, payload: &Heard) -> bool {
      silence(payload);
      true
   }

   fn row_fits(_tag: Hook, _target: On, id: u64) -> bool {
      Some(id) != app::me()
   }

   fn row_children(_tag: Hook, _target: On, id: u64) -> Vec<Choice> {
      let label = if silenced(id) {
         "Let their pings through again"
      } else {
         "Silence their pings"
      };
      vec![Choice::new(label)]
   }

   async fn row_chosen(_tag: Hook, _child: Option<u32>, _target: On, id: u64) {
      if ids_in(&Options::load().users).contains(&id) {
         screen::toast(
            "This person is in the plugin settings. Remove them there to hear their pings again",
         );
         return;
      }
      let now_silenced = STATE.with_borrow_mut(|state| {
         let added = if state.picked.remove(&id) {
            false
         } else {
            state.picked.insert(id);
            true
         };
         save_picked(&state.picked);
         added
      });
      if now_silenced {
         screen::toast("Their pings are silenced. Their messages still show");
      } else {
         screen::toast("Their pings come through again");
      }
   }
}
