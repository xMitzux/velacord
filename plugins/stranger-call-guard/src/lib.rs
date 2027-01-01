mod friends;

use std::collections::{
   HashMap,
   HashSet,
};

use velacord_sdk::{
   Hold,
   Tree,
   app,
   data,
   events,
   events::{
      Event,
      Heard,
      Only,
   },
   names,
   past,
   screen,
   screen::Note,
};

const CALL_CHANGED: &str = "CALL_UPDATE";
const PRIVATE_PREFIX: &str = "00000000000000000000:%";

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Calls,
   Channels,
   Relations,
   Ended,
   Missed,
}

velacord_sdk::options! {
   groups = switch(on),
      "Also group calls",
      "Silence group calls too when nobody in the group is your friend";

   notify = switch(on),
      "Tell me quietly",
      "Send a silent notification that someone who isn't your friend tried to call";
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
}

velacord_sdk::memory! {
   STATE: State;
}

fn ids(list: Option<Tree>) -> Vec<u64> {
   list
      .map(|list| {
         list
            .items()
            .iter()
            .filter_map(|item| item.as_id().or_else(|| item.id("id")))
            .collect()
      })
      .unwrap_or_default()
}

fn learn_channel(json: &Tree) {
   if json
      .at("guild_id")
      .is_some_and(|guild| guild.sort() != data::Kind::Nothing)
   {
      return;
   }
   let Some(id) = json.id("id") else {
      return;
   };
   let kind = json.whole("type");
   if !matches!(kind, Some(names::DM | names::GROUP_CHAT)) {
      return;
   }
   let mut people = ids(json.at("recipient_ids"));
   if people.is_empty() {
      people = ids(json.at("recipients"));
   }
   let mut names = Vec::new();
   if let Some(recipients) = json.at("recipients") {
      for person in recipients.items() {
         if let (Some(user), Some(name)) = (person.id("id"), its_name(&person)) {
            names.push((user, name));
         }
      }
   }
   let name = json.text("name").filter(|name| !name.is_empty());
   STATE.with_borrow_mut(|state| {
      state.chats.insert(id, Chat {
         group: kind == Some(names::GROUP_CHAT),
         people,
         name,
      });
      state.names.extend(names);
   });
}

fn its_name(person: &Tree) -> Option<String> {
   ["global_name", "username"]
      .into_iter()
      .find_map(|key| person.text(key).filter(|name| !name.is_empty()))
}

async fn load_chats() {
   let rows = past::rows("SELECT CAST(v AS TEXT) FROM channels WHERE k LIKE ?", vec![
      PRIVATE_PREFIX.to_owned(),
   ])
   .await;
   for row in &rows {
      if let Some(json) = row.tree(0) {
         learn_channel(&json);
      }
   }
}

fn from_stranger(channel: u64, groups: bool) -> bool {
   if !friends::loaded() {
      return false;
   }
   let me = app::me();
   STATE.with_borrow(|state| {
      let Some(chat) = state.chats.get(&channel) else {
         return false;
      };
      if chat.group && !groups {
         return false;
      }
      let others = chat
         .people
         .iter()
         .filter(|person| Some(**person) != me)
         .collect::<Vec<_>>();
      !others.is_empty() && others.iter().all(|person| !friends::is_friend(**person))
   })
}

fn without_me(call: &Tree, me: u64) -> bool {
   let Some(ringing) = call.at("ringing") else {
      return false;
   };
   let list = ringing.items();
   let kept = list
      .iter()
      .filter(|id| id.as_id() != Some(me))
      .map(|it| it.json(false))
      .collect::<Vec<_>>();
   kept.len() != list.len() && call.change("ringing", &format!("[{}]", kept.join(",")))
}

async fn tell(channel: u64) {
   let (chat, names) =
      STATE.with_borrow(|state| (state.chats.get(&channel).cloned(), state.names.clone()));
   let Some(chat) = chat else {
      return;
   };
   let me = app::me();
   let mut who = Vec::new();
   for person in chat
      .people
      .iter()
      .filter(|person| Some(**person) != me)
      .take(3)
   {
      match names.get(person) {
         Some(name) => who.push(name.clone()),
         None => who.push(names::person(*person).await),
      }
   }
   let body = if chat.group {
      format!(
         "A group call in {} rang quietly because nobody there is your friend",
         chat.name.unwrap_or_else(|| who.join(", "))
      )
   } else {
      format!(
         "{} called you. The call rang quietly because they aren't your friend",
         who.join(", ")
      )
   };
   screen::notify(&Note::new("Call from a stranger", &body));
}

struct StrangerCallGuard;

#[velacord_sdk::plugin(
   tags: Hook,
   options: Options,
   description: "Keeps calls from people who aren't your friends from ringing, a common start of screen share scams, and tells you about them quietly",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for StrangerCallGuard {
   async fn start() -> Result<(), String> {
      let all = Only::ALL;
      events::listen_first(Hook::Calls, Event::CallCreate, all).hold()?;
      events::listen_first(Hook::Channels, Event::ChannelCreate, all).hold()?;
      events::listen_first(Hook::Calls, CALL_CHANGED, all).offer("no call updates");
      events::watch(friends::EVENTS.map(|event| (Hook::Relations, event)));
      events::listen(Hook::Ended, Event::CallDelete, all).offer("no call ends");
      friends::load().await;
      load_chats().await;
      Ok(())
   }

   fn passes(tag: Hook, payload: &Heard) -> bool {
      let json = payload;
      if tag == Hook::Channels {
         learn_channel(&json);
         return true;
      }
      let (Some(me), Some(channel)) = (app::me(), json.channel()) else {
         return true;
      };
      let options = Options::load();
      if !from_stranger(channel, options.groups) || !without_me(&json, me) {
         return true;
      }
      let first = STATE.with_borrow_mut(|state| state.silenced.insert(channel));
      if first && options.notify {
         STATE.with_borrow_mut(|state| state.pending.push(channel));
         app::later(Hook::Missed, channel);
      }
      true
   }

   async fn heard(tag: Hook, payload: &Heard) {
      let json = payload;
      match tag {
         Hook::Relations => friends::handle(&payload.name, &json),
         Hook::Ended => {
            if let Some(channel) = json.channel() {
               STATE.with_borrow_mut(|state| state.silenced.remove(&channel));
            }
         },
         _ => {},
      }
   }

   async fn later(tag: Hook, id: u64) {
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

   async fn account(_user: u64) {
      friends::load().await;
   }
}
