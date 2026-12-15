use std::{
   cell::RefCell,
   collections::BTreeSet,
};

use exports::velacord::plugin::rewrite_handler::Verdict;
use velacord::plugin::{
   gateway::{
      Filter,
      Payload,
      Subscription,
   },
   host::current_user,
   json::{
      Kind,
      Value,
   },
   log::{
      Level,
      write,
   },
   rewrite::{
      intercept,
      set_raw_json,
   },
   storage,
   types::Icon,
   ui::{
      Action,
      Choice,
      MenuAction,
      MenuTarget,
      add_menu_action,
      toast,
   },
};
use velacord_sdk::Event;

const PICKED_KEY: &str = "picked";

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "users",
      title = "People to silence (user IDs)",
      description = "User IDs separated by commas. Their messages still show, they just can't ping you. DMs from them still count as unread. You can also right-click someone and pick Silence pings",
      default = ""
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
   hooks:  Vec<Subscription>,
   menu:   Option<Action>,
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
   storage::get(PICKED_KEY)
      .and_then(|text| Value::parse(&text))
      .map(|list| {
         list
            .items()
            .iter()
            .filter_map(|item| item.text().and_then(|id| id.parse().ok()).or_else(|| item.unsigned()))
            .collect()
      })
      .unwrap_or_default()
}

fn save_picked(picked: &BTreeSet<u64>) {
   let list = picked.iter().map(|id| format!("\"{id}\"")).collect::<Vec<_>>().join(",");
   if let Err(err) = storage::set(PICKED_KEY, &format!("[{list}]")) {
      write(Level::Warn, &format!("silence-users: saving failed: {err:?}"));
      toast("Couldn't save who you silenced");
   }
}

fn silenced(user: u64) -> bool {
   ids_in(&Options::load().users).contains(&user) || STATE.with_borrow(|state| state.picked.contains(&user))
}

fn author_of(message: &Value) -> Option<u64> {
   let id = message.get("author")?.get("id")?;
   id.text().and_then(|id| id.parse().ok()).or_else(|| id.unsigned())
}

fn has_pings(message: &Value) -> bool {
   let listed = |key: &str| {
      message
         .get(key)
         .is_some_and(|list| list.kind() == Kind::Array && !list.items().is_empty())
   };
   listed("mentions")
      || listed("mention_roles")
      || message.get("mention_everyone").and_then(|flag| flag.boolean()) == Some(true)
}

fn silence(message: &Value) -> bool {
   let Some(author) = author_of(message) else {
      return false;
   };
   if Some(author) == current_user() || !silenced(author) || !has_pings(message) {
      return false;
   }
   message.set("mentions", "[]");
   message.set("mention_roles", "[]");
   message.set("mention_everyone", "false");
   true
}

fn menu_row() -> MenuAction {
   MenuAction {
      row:         Choice {
         label:  "Silence pings".to_owned(),
         icon:   Some(Icon::Mana("BellSlash".to_owned())),
         danger: false,
      },
      priority:    0,
      conditional: true,
      children:    vec![Choice {
         label:  "Silence their pings".to_owned(),
         icon:   None,
         danger: false,
      }],
   }
}

struct SilenceUsers;

#[velacord_sdk::plugin(
   grants: [rewrite],
   settings: Options,
   tags: Hook,
   description: "Stops people you pick from pinging you, while their messages still show as normal",
   warning: "Saves the IDs of the people you silence with a right click on this PC. Nothing is sent anywhere",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for SilenceUsers {
   async fn init() -> Result<(), String> {
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let hooks = vec![
         intercept(Hook::Message.into(), Event::MessageCreate.name(), all)
            .map_err(|err| format!("no message events: {err:?}"))?,
         intercept(Hook::Message.into(), Event::MessageUpdate.name(), all)
            .map_err(|err| format!("no message events: {err:?}"))?,
      ];
      let menu = add_menu_action(Hook::Menu.into(), MenuTarget::User, &menu_row())
         .inspect_err(|err| write(Level::Info, &format!("silence-users: no menu row: {}", err.name())))
         .ok();
      let picked = load_picked();
      STATE.with_borrow_mut(|state| {
         state.picked = picked;
         state.hooks = hooks;
         state.menu = menu;
      });
      Ok(())
   }

   fn rewrite(_tag: Hook, payload: &Payload) -> Verdict {
      let json = payload.json();
      if silence(&json) {
         let _ = set_raw_json(payload, &json.to_text());
      }
      Verdict::Keep
   }

   fn menu_action_visible(_tag: Hook, _target: MenuTarget, id: u64) -> bool {
      Some(id) != current_user()
   }

   fn menu_children(_tag: Hook, _target: MenuTarget, id: u64) -> Vec<Choice> {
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

   async fn menu_action(_tag: Hook, _child: Option<u32>, _target: MenuTarget, id: u64) {
      if ids_in(&Options::load().users).contains(&id) {
         toast("This person is in the plugin settings. Remove them there to hear their pings again");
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
         toast("Their pings are silenced. Their messages still show");
      } else {
         toast("Their pings come through again");
      }
   }
}
