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

use velacord::plugin::{
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::current_user,
   json::{
      Kind as JsonKind,
      Value,
   },
   log::{
      Level,
      write,
   },
   storage,
   ui::{
      Decorator,
      Piece,
      Rendered,
      decorate,
      notify,
   },
};
use velacord_sdk::{
   Decoration,
   Event,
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

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "servers",
      title = "Also in servers",
      description = "Watch payment details people post in servers too, not only in DMs and group chats",
      default = false
   )]
   servers: bool,
   #[setting(
      key = "mark",
      title = "Mark the message",
      description = "Put a warning in the header of the message with the changed details",
      default = true
   )]
   mark:    bool,
}

#[derive(Default)]
struct State {
   marked:    HashSet<u64>,
   order:     VecDeque<u64>,
   decorator: Option<Decorator>,
   hooks:     Vec<Subscription>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn key(user: u64) -> String {
   format!("u:{user}")
}

fn seen(user: u64) -> Vec<String> {
   storage::get(&key(user)).and_then(|text| Vec::<String>::parse(&text)).unwrap_or_default()
}

fn store(user: u64, list: &[String]) {
   if let Err(err) = storage::set(&key(user), &list.to_json()) {
      write(Level::Warn, &format!("payment-detail-watch: saving: {}", err.name()));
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
         decorator.invalidate(Some(message));
      }
   });
}

fn name_of(author: &Value) -> String {
   ["global_name", "username"]
      .into_iter()
      .find_map(|key| author.get(key)?.text().filter(|name| !name.trim().is_empty()))
      .unwrap_or_else(|| "Someone".to_owned())
}

fn check(json: &Value) {
   let options = Options::load();
   let in_server = json.get("guild_id").is_some_and(|guild| guild.kind() != JsonKind::Null);
   if in_server && !options.servers {
      return;
   }
   let Some(author) = json.get("author") else {
      return;
   };
   let Some(user) = author.get("id").and_then(|id| id.unsigned()) else {
      return;
   };
   if Some(user) == current_user() {
      return;
   }
   let content = json.get("content").and_then(|content| content.text()).unwrap_or_default();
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
   if options.mark && let Some(id) = json.get("id").and_then(|id| id.unsigned()) {
      mark(id);
   }
   let what = changed.iter().map(|detail| format!("a new {} ({})", detail.kind.words(), detail.hint())).collect::<Vec<_>>().join(" and ");
   let friend = friends::is_friend(user);
   let advice = if friend {
      "If you pay them, confirm it with them another way first, their account may be hacked"
   } else {
      "Check with them another way before you send money"
   };
   notify(
      "Payment details changed",
      Some(&format!("{} sent {what}, different from what they sent before. {advice}", name_of(&author))),
      true,
   );
}

struct PaymentDetailWatch;

#[velacord_sdk::plugin(
   tags: Hook,
   grants: [gateway],
   settings: Options,
   description: "Remembers the bank accounts, wallet addresses and PayPal links people send you and warns you when someone suddenly sends different ones, a classic sign of fraud or a hacked friend",
   version: "1.0.1",
   author: "Velacord",
   warning: "Saves who sent you payment details and a fingerprint of each on this PC, not the details themselves",
   enabled: false,
)]
impl Plugin for PaymentDetailWatch {
   async fn init() -> Result<(), String> {
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = vec![subscribe(Hook::Messages.into(), Event::MessageCreate.name(), all)?];
      for event in friends::EVENTS {
         match subscribe(Hook::Relations.into(), event, all) {
            Ok(held) => hooks.push(held),
            Err(err) => write(Level::Info, &format!("payment-detail-watch: no {event} events: {}", err.name())),
         }
      }
      let decorator = match decorate(Hook::Header.into(), Decoration::MessageHeader.name(), 0) {
         Ok(decorator) => Some(decorator),
         Err(err) => {
            write(Level::Info, &format!("payment-detail-watch: no header decoration: {}", err.name()));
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

   fn render(_tag: Hook, id: u64) -> Option<Rendered> {
      STATE.with_borrow(|state| state.marked.contains(&id)).then(|| Rendered {
         pieces: vec![Piece {
            text:  "changed payment details".to_owned(),
            color: Some(RED),
            icons: Vec::new(),
         }],
         tint:   None,
      })
   }

   async fn gateway_event(tag: Hook, payload: &Payload) {
      let json = payload.json();
      match tag {
         Hook::Messages => check(&json),
         Hook::Relations => friends::handle(&payload.event(), &json),
         Hook::Header => {},
      }
   }
}
