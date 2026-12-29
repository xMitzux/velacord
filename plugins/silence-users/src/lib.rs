use std::{
   cell::RefCell,
   collections::BTreeSet,
};

use velacord_sdk::{
   Icon,
   Tree,
   app,
   data::Kind,
   events::{
      self,
      Event,
      Heard,
      Listener,
      Only,
   },
   menus::{
      self,
      Choice,
      Entry,
      On,
      Row,
   },
   screen,
   store,
};

const PICKED_KEY: &str = "picked";

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "users",
      title = "People to silence (user IDs)",
      about = "User IDs separated by commas. Their messages still show, they just can't ping you. DMs from them still count as unread. You can also right-click someone and pick Silence pings",
      usual = ""
   )]
   users: String,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Message,
   Menu,
}

#[derive(Default)]
struct State {
   picked: BTreeSet<u64>,
   hooks:  Vec<Listener>,
   menu:   Option<Entry>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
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

fn author_of(message: &Tree) -> Option<u64> {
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
   let Some(author) = author_of(message) else {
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

fn menu_row() -> Row {
   Row {
      face:       Choice {
         label:  "Silence pings".to_owned(),
         icon:   Some(Icon::Named("BellSlash".to_owned())),
         danger: false,
      },
      order:      0,
      asks_first: true,
      children:   vec![Choice {
         label:  "Silence their pings".to_owned(),
         icon:   None,
         danger: false,
      }],
   }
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
      let hooks = vec![
         events::listen_first(Hook::Message, Event::MessageCreate, all)
            .map_err(|err| format!("no message events: {err:?}"))?,
         events::listen_first(Hook::Message, Event::MessageUpdate, all)
            .map_err(|err| format!("no message events: {err:?}"))?,
      ];
      let menu = menus::add(Hook::Menu, On::Person, &menu_row())
         .inspect_err(|err| app::note(&format!("silence-users: no menu row: {}", err.name())))
         .ok();
      let picked = load_picked();
      STATE.with_borrow_mut(|state| {
         state.picked = picked;
         state.hooks = hooks;
         state.menu = menu;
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
      vec![Choice {
         label:  label.to_owned(),
         icon:   None,
         danger: false,
      }]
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
