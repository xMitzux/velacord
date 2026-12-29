mod cache;
mod friends;
mod pay;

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
   marks::{
      self,
      Drawing,
      Marker,
      Piece,
      Place,
   },
   screen::{
      self,
      Note,
   },
   store,
};

const RED: u32 = 0xFFF2_3F43;
const MOST_PER_PERSON: usize = 20;
const MARKED: usize = 500;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Messages,
   Relations,
   Header,
}

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "servers",
      title = "Also in servers",
      about = "Watch payment details people post in servers too, not only in DMs and group chats",
      usual = false
   )]
   servers: bool,
   #[option(
      key = "mark",
      title = "Mark the message",
      about = "Put a warning in the header of the message with the changed details",
      usual = true
   )]
   mark:    bool,
}

#[derive(Default)]
struct State {
   marked:    HashSet<u64>,
   order:     VecDeque<u64>,
   decorator: Option<Marker>,
   hooks:     Vec<Listener>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn key(user: u64) -> String {
   format!("u:{user}")
}

fn seen(user: u64) -> Vec<String> {
   store::load::<Vec<String>>(&key(user)).unwrap_or_default()
}

fn store(user: u64, list: &[String]) {
   if let Err(err) = store::save(&key(user), list) {
      app::warn(&format!("payment-detail-watch: saving: {}", err.name()));
   }
}

fn mark(message: u64) {
   STATE.with_borrow_mut(|state| {
      if state.marked.insert(message) {
         state.order.push_back(message);
      }
      while state.order.len() > MARKED {
         if let Some(old) = state.order.pop_front() {
            state.marked.remove(&old);
         }
      }
      if let Some(decorator) = &state.decorator {
         decorator.refresh(Some(message));
      }
   });
}

fn name_of(author: &Tree) -> String {
   ["global_name", "username"]
      .into_iter()
      .find_map(|key| {
         author
            .field(key)?
            .as_text()
            .filter(|name| !name.trim().is_empty())
      })
      .unwrap_or_else(|| "Someone".to_owned())
}

fn check(json: &Tree) {
   let options = Options::load();
   let in_server = json
      .at("guild_id")
      .is_some_and(|guild| guild.sort() != data::Kind::Nothing);
   if in_server && !options.servers {
      return;
   }
   let Some(author) = json.at("author") else {
      return;
   };
   let Some(user) = author.id("id") else {
      return;
   };
   if Some(user) == app::me() {
      return;
   }
   let content = json.text("content").unwrap_or_default();
   let found = pay::details(&content);
   if found.is_empty() {
      return;
   }
   let mut known = seen(user);
   let mut changed = Vec::new();
   for detail in &found {
      let print = detail.fingerprint();
      if known.contains(&print) {
         continue;
      }
      if known.iter().any(|old| old.starts_with(detail.kind.code())) {
         changed.push(detail.clone());
      }
      known.push(print);
   }
   if known.len() > MOST_PER_PERSON {
      let extra = known.len() - MOST_PER_PERSON;
      known.drain(..extra);
   }
   store(user, &known);
   if changed.is_empty() {
      return;
   }
   if options.mark
      && let Some(id) = json.id("id")
   {
      mark(id);
   }
   let what = changed
      .iter()
      .map(|detail| format!("a new {} ({})", detail.kind.words(), detail.hint()))
      .collect::<Vec<_>>()
      .join(" and ");
   let friend = friends::is_friend(user);
   let advice = if friend {
      "If you pay them, confirm it with them another way first, their account may be hacked"
   } else {
      "Check with them another way before you send money"
   };
   screen::notify(
      &Note::new(
         "Payment details changed",
         &format!(
            "{} sent {what}, different from what they sent before. {advice}",
            name_of(&author)
         ),
      )
      .stay(),
   );
}

struct PaymentDetailWatch;

#[velacord_sdk::plugin(
   tags: Hook,
   options: Options,
   description: "Remembers the bank accounts, wallet addresses and PayPal links people send you and warns you when someone suddenly sends different ones, a classic sign of fraud or a hacked friend",
   version: "1.0.1",
   author: "Velacord",
   warning: "Saves who sent you payment details and a fingerprint of each on this PC, not the details themselves",
   enabled: false,
)]
impl Plugin for PaymentDetailWatch {
   async fn start() -> Result<(), String> {
      let all = Only::ALL;
      let mut hooks = vec![events::listen(Hook::Messages, Event::MessageCreate, all)?];
      for event in friends::EVENTS {
         match events::listen(Hook::Relations, event, all) {
            Ok(held) => hooks.push(held),
            Err(err) => {
               app::note(&format!(
                  "payment-detail-watch: no {event} events: {}",
                  err.name()
               ))
            },
         }
      }
      let decorator = match marks::add(Hook::Header, Place::MessageHeader, 0) {
         Ok(decorator) => Some(decorator),
         Err(err) => {
            app::note(&format!(
               "payment-detail-watch: no header decoration: {}",
               err.name()
            ));
            None
         },
      };
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.decorator = decorator;
      });
      friends::load().await;
      Ok(())
   }

   fn draw(_tag: Hook, id: u64) -> Option<Drawing> {
      STATE
         .with_borrow(|state| state.marked.contains(&id))
         .then(|| {
            Drawing {
               pieces: vec![Piece {
                  text:    "changed payment details".to_owned(),
                  color:   Some(RED),
                  symbols: Vec::new(),
               }],
               wash:   None,
            }
         })
   }

   async fn heard(tag: Hook, payload: &Heard) {
      let json = payload;
      match tag {
         Hook::Messages => check(&json),
         Hook::Relations => friends::handle(&payload.name.clone(), &json),
         Hook::Header => {},
      }
   }
}
