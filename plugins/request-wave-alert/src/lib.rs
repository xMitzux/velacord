mod cache;
mod friends;

use std::{
   cell::RefCell,
   collections::{
      HashSet,
      VecDeque,
   },
};

use velacord_sdk::{
   Tree,
   app,
   data,
   events::{
      self,
      Event,
      Heard,
      Listener,
      Only,
   },
   screen::{
      self,
      Note,
   },
};

const MINUTE_MS: u64 = 60_000;
const DISCORD_EPOCH: u64 = 1_420_070_400_000;
const NEW_CHAT_MS: u64 = 86_400_000;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Requests,
   Messages,
   Relations,
}

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "count",
      title = "Strangers in a wave",
      about = "How many friend requests and first DMs from strangers count as a wave, from 3 to 50",
      usual = 5.0
   )]
   count:   f64,
   #[option(
      key = "minutes",
      title = "Within minutes",
      about = "How close together they have to arrive, from 10 to 240 minutes",
      usual = 60.0
   )]
   minutes: f64,
   #[option(
      key = "dms",
      title = "Count first DMs too",
      about = "Count the first message from people who aren't your friends, not only friend requests",
      usual = true
   )]
   dms:     bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
   Request,
   Dm,
}

#[derive(Default)]
struct State {
   arrivals: VecDeque<(u64, u64, Kind, String)>,
   talked:   HashSet<u64>,
   alerted:  u64,
   hooks:    Vec<Listener>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

#[expect(
   clippy::cast_possible_truncation,
   clippy::cast_sign_loss,
   reason = "clamped first"
)]
fn limits() -> (usize, u64, bool) {
   let options = Options::load();
   let count = if options.count.is_finite() {
      options.count.clamp(3.0, 50.0)
   } else {
      5.0
   };
   let minutes = if options.minutes.is_finite() {
      options.minutes.clamp(10.0, 240.0)
   } else {
      60.0
   };
   (count as usize, minutes as u64 * MINUTE_MS, options.dms)
}

fn name_of(person: &Tree) -> String {
   ["global_name", "username"]
      .into_iter()
      .find_map(|key| {
         person
            .field(key)?
            .as_text()
            .filter(|name| !name.trim().is_empty())
      })
      .unwrap_or_else(|| "someone".to_owned())
}

fn arrive(user: u64, kind: Kind, name: String) {
   let (count, window, _) = limits();
   let at = app::clock();
   let alert = STATE.with_borrow_mut(|state| {
      while state
         .arrivals
         .front()
         .is_some_and(|(when, ..)| at.saturating_sub(*when) > window)
      {
         state.arrivals.pop_front();
      }
      if state
         .arrivals
         .iter()
         .any(|(_, known, seen, _)| *known == user && *seen == kind)
      {
         return None;
      }
      state.arrivals.push_back((at, user, kind, name));
      if state.arrivals.len() < count || at.saturating_sub(state.alerted) < window {
         return None;
      }
      state.alerted = at;
      Some(state.arrivals.iter().cloned().collect::<Vec<_>>())
   });
   if let Some(wave) = alert {
      tell(&wave, window);
   }
}

fn tell(wave: &[(u64, u64, Kind, String)], window: u64) {
   let requests = wave
      .iter()
      .filter(|(.., kind, _)| *kind == Kind::Request)
      .count();
   let dms = wave.len() - requests;
   let mut parts = Vec::new();
   if requests > 0 {
      parts.push(if requests == 1 {
         "1 friend request".to_owned()
      } else {
         format!("{requests} friend requests")
      });
   }
   if dms > 0 {
      parts.push(if dms == 1 {
         "1 new DM".to_owned()
      } else {
         format!("{dms} new DMs")
      });
   }
   let names = wave
      .iter()
      .map(|(.., name)| name.as_str())
      .take(4)
      .collect::<Vec<_>>()
      .join(", ");
   let minutes = window / MINUTE_MS;
   screen::notify(
      &Note::new("A wave of strangers", &format!(
         "{} from strangers in the last {minutes} minutes, like {names}. Your name may have been posted somewhere. You can limit who may add or message you under Privacy & Safety",
         parts.join(" and ")
      )).stay());
}

struct RequestWaveAlert;

#[velacord_sdk::plugin(
   tags: Hook,
   options: Options,
   description: "Warns you when lots of strangers suddenly send friend requests or DMs, a sign your name was posted in a raid or scam list",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for RequestWaveAlert {
   async fn start() -> Result<(), String> {
      let all = Only::ALL;
      let mut hooks = Vec::new();
      for (hook, event) in [
         (Hook::Requests, Event::RelationshipAdd.name()),
         (Hook::Messages, Event::MessageCreate.name()),
      ] {
         match events::listen(hook, event, all) {
            Ok(held) => hooks.push(held),
            Err(err) => {
               app::note(&format!(
                  "request-wave-alert: no {event} events: {}",
                  err.name()
               ))
            },
         }
      }
      for event in friends::EVENTS {
         match events::listen(Hook::Relations, event, all) {
            Ok(held) => hooks.push(held),
            Err(err) => {
               app::note(&format!(
                  "request-wave-alert: no {event} events: {}",
                  err.name()
               ))
            },
         }
      }
      STATE.with_borrow_mut(|state| state.hooks = hooks);
      friends::load().await;
      Ok(())
   }

   async fn heard(tag: Hook, payload: &Heard) {
      let json = payload;
      match tag {
         Hook::Relations => friends::handle(&payload.name.clone(), &json),
         Hook::Requests => {
            if json.whole("type") != Some(3) {
               return;
            }
            let Some(user) = json.at("user") else {
               return;
            };
            if let Some(id) = user.id("id") {
               arrive(id, Kind::Request, name_of(&user));
            }
         },
         Hook::Messages => {
            if !limits().2 || !friends::loaded() {
               return;
            }
            if json
               .at("guild_id")
               .is_some_and(|guild| guild.sort() != data::Kind::Nothing)
            {
               return;
            }
            let Some(author) = json.at("author") else {
               return;
            };
            let Some(id) = author.id("id") else {
               return;
            };
            if Some(id) == app::me() || friends::is_friend(id) || author.truth("bot") == Some(true)
            {
               return;
            }
            if !STATE.with_borrow_mut(|state| state.talked.insert(id)) {
               return;
            }
            let channel = json.id("channel_id").unwrap_or(0);
            let opened = (channel >> 22) + DISCORD_EPOCH;
            if app::clock().saturating_sub(opened) < NEW_CHAT_MS {
               arrive(id, Kind::Dm, name_of(&author));
            }
         },
      }
   }
}
