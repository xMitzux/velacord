mod cache;
mod friends;

use std::{
   cell::RefCell,
   collections::{
      HashMap,
      HashSet,
   },
};

use exports::velacord::plugin::rewrite_handler::Verdict;
use velacord::plugin::{
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::{
      current_user,
      defer,
   },
   json::{
      Kind as JsonKind,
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
   ui::notify,
};
use velacord_sdk::Event;

const CALL_UPDATE: &str = "CALL_UPDATE";
const PRIVATE_PREFIX: &str = "00000000000000000000:%";

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Calls,
   Channels,
   Relations,
   Ended,
   Missed,
}

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "groups",
      title = "Also group calls",
      description = "Silence group calls too when nobody in the group is your friend",
      default = true
   )]
   groups: bool,
   #[setting(
      key = "notify",
      title = "Tell me quietly",
      description = "Send a silent notification that someone who isn't your friend tried to call",
      default = true
   )]
   notify: bool,
}

#[derive(Clone)]
struct Chat {
   group:  bool,
   people: Vec<u64>,
   name:   Option<String>,
}

#[derive(Default)]
struct State {
   chats:    HashMap<u64, Chat>,
   names:    HashMap<u64, String>,
   silenced: HashSet<u64>,
   pending:  Vec<u64>,
   hooks:    Vec<Subscription>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn ids(list: Option<Value>) -> Vec<u64> {
   list.map(|list| {
      list.items()
         .iter()
         .filter_map(|item| item.unsigned().or_else(|| item.get("id").and_then(|id| id.unsigned())))
         .collect()
   })
   .unwrap_or_default()
}

fn learn_channel(json: &Value) {
   if json.get("guild_id").is_some_and(|guild| guild.kind() != JsonKind::Null) {
      return;
   }
   let Some(id) = json.get("id").and_then(|id| id.unsigned()) else {
      return;
   };
   let kind = json.get("type").and_then(|kind| kind.integer());
   if !matches!(kind, Some(cache::DM | cache::GROUP_DM)) {
      return;
   }
   let mut people = ids(json.get("recipient_ids"));
   if people.is_empty() {
      people = ids(json.get("recipients"));
   }
   let mut names = Vec::new();
   if let Some(recipients) = json.get("recipients") {
      for person in recipients.items() {
         if let (Some(user), Some(name)) = (person.get("id").and_then(|id| id.unsigned()), name_of(&person)) {
            names.push((user, name));
         }
      }
   }
   let name = json.get("name").and_then(|name| name.text()).filter(|name| !name.is_empty());
   STATE.with_borrow_mut(|state| {
      state.chats.insert(id, Chat {
         group: kind == Some(cache::GROUP_DM),
         people,
         name,
      });
      state.names.extend(names);
   });
}

fn name_of(person: &Value) -> Option<String> {
   ["global_name", "username"]
      .into_iter()
      .find_map(|key| person.get(key)?.text().filter(|name| !name.is_empty()))
}

async fn load_chats() {
   let rows = cache::rows("SELECT CAST(v AS TEXT) FROM channels WHERE k LIKE ?", vec![PRIVATE_PREFIX.to_owned()]).await;
   for row in &rows {
      if let Some(json) = cache::cell_text(row.first()).and_then(|text| Value::parse(&text)) {
         learn_channel(&json);
      }
   }
}

fn from_stranger(channel: u64, groups: bool) -> bool {
   if !friends::loaded() {
      return false;
   }
   let me = current_user();
   STATE.with_borrow(|state| {
      let Some(chat) = state.chats.get(&channel) else {
         return false;
      };
      if chat.group && !groups {
         return false;
      }
      let others = chat.people.iter().filter(|person| Some(**person) != me).collect::<Vec<_>>();
      !others.is_empty() && others.iter().all(|person| !friends::is_friend(**person))
   })
}

fn without_me(call: &Value, me: u64) -> bool {
   let Some(ringing) = call.get("ringing") else {
      return false;
   };
   let list = ringing.items();
   let kept = list.iter().filter(|id| id.unsigned() != Some(me)).map(Value::to_text).collect::<Vec<_>>();
   kept.len() != list.len() && call.set("ringing", &format!("[{}]", kept.join(",")))
}

async fn tell(channel: u64) {
   let (chat, names) = STATE.with_borrow(|state| (state.chats.get(&channel).cloned(), state.names.clone()));
   let Some(chat) = chat else {
      return;
   };
   let me = current_user();
   let mut who = Vec::new();
   for person in chat.people.iter().filter(|person| Some(**person) != me).take(3) {
      match names.get(person) {
         Some(name) => who.push(name.clone()),
         None => who.push(cache::user_name(*person).await),
      }
   }
   let body = if chat.group {
      format!("A group call in {} rang quietly because nobody there is your friend", chat.name.unwrap_or_else(|| who.join(", ")))
   } else {
      format!("{} called you. The call rang quietly because they aren't your friend", who.join(", "))
   };
   notify("Call from a stranger", Some(&body), false);
}

struct StrangerCallGuard;

#[velacord_sdk::plugin(
   tags: Hook,
   grants: [rewrite],
   settings: Options,
   description: "Keeps calls from people who aren't your friends from ringing, a common start of screen share scams, and tells you about them quietly",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for StrangerCallGuard {
   async fn init() -> Result<(), String> {
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = vec![
         intercept(Hook::Calls.into(), Event::CallCreate.name(), all)?,
         intercept(Hook::Channels.into(), Event::ChannelCreate.name(), all)?,
      ];
      match intercept(Hook::Calls.into(), CALL_UPDATE, all) {
         Ok(held) => hooks.push(held),
         Err(err) => write(Level::Info, &format!("stranger-call-guard: no call updates: {}", err.name())),
      }
      for event in friends::EVENTS {
         match subscribe(Hook::Relations.into(), event, all) {
            Ok(held) => hooks.push(held),
            Err(err) => write(Level::Info, &format!("stranger-call-guard: no {event} events: {}", err.name())),
         }
      }
      match subscribe(Hook::Ended.into(), Event::CallDelete.name(), all) {
         Ok(held) => hooks.push(held),
         Err(err) => write(Level::Info, &format!("stranger-call-guard: no call ends: {}", err.name())),
      }
      STATE.with_borrow_mut(|state| state.hooks = hooks);
      friends::load().await;
      load_chats().await;
      Ok(())
   }

   fn rewrite(tag: Hook, payload: &Payload) -> Verdict {
      let json = payload.json();
      if tag == Hook::Channels {
         learn_channel(&json);
         return Verdict::Keep;
      }
      let (Some(me), Some(channel)) = (current_user(), json.get("channel_id").and_then(|id| id.unsigned())) else {
         return Verdict::Keep;
      };
      let options = Options::load();
      if !from_stranger(channel, options.groups) || !without_me(&json, me) {
         return Verdict::Keep;
      }
      if set_raw_json(payload, &json.to_text()).is_err() {
         return Verdict::Keep;
      }
      let first = STATE.with_borrow_mut(|state| state.silenced.insert(channel));
      if first && options.notify {
         STATE.with_borrow_mut(|state| state.pending.push(channel));
         defer(Hook::Missed.into(), channel);
      }
      Verdict::Keep
   }

   async fn gateway_event(tag: Hook, payload: &Payload) {
      let json = payload.json();
      match tag {
         Hook::Relations => friends::handle(&payload.event(), &json),
         Hook::Ended => {
            if let Some(channel) = json.get("channel_id").and_then(|id| id.unsigned()) {
               STATE.with_borrow_mut(|state| state.silenced.remove(&channel));
            }
         },
         _ => {},
      }
   }

   async fn deferred(tag: Hook, id: u64) {
      if tag != Hook::Missed {
         return;
      }
      let wanted = STATE.with_borrow_mut(|state| {
         let had = state.pending.contains(&id);
         state.pending.retain(|channel| *channel != id);
         had
      });
      if wanted {
         tell(id).await;
      }
   }
}
