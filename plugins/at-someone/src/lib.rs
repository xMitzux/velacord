mod words;

use std::{
   cell::{
      Cell as Counter,
      RefCell,
   },
   collections::{
      HashMap,
      HashSet,
      VecDeque,
   },
};

use exports::velacord::plugin::{
   composer_handler::KeyVerdict,
   messages_handler::Verdict,
};
use velacord::plugin::{
   composer::{
      KeyHook,
      Keystroke,
      hook_keys,
   },
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::{
      current_user,
      defer,
      now,
      sleep,
   },
   json::Value,
   log::{
      Level,
      write,
   },
   messages::{
      SendHook,
      hook_send,
   },
   stores::{
      Cell,
      sql,
   },
   types::Place,
   ui::{
      copy,
      insert_composer,
      toast,
   },
};
use velacord_sdk::Event;

use crate::words::Dice;

const LOAD: u32 = 1;
const RESTORE: u32 = 2;
const RESTORE_DELAY_MS: u32 = 300;
const PER_CHANNEL: usize = 60;
const MOST_CHANNELS: usize = 300;
const TRIGGER: &str = "@someone";

#[derive(Clone, velacord_sdk::Settings)]
struct Options {
   #[setting(key = "bots", title = "Bots can be picked too", default = false)]
   bots: bool,
}

#[derive(Default)]
struct Seen {
   people:  HashMap<u64, VecDeque<u64>>,
   bots:    HashSet<u64>,
   loaded:  HashSet<u64>,
   loading: HashSet<u64>,
}

struct Hooks {
   _send:    SendHook,
   _keys:    Option<KeyHook>,
   _created: Option<Subscription>,
}

thread_local! {
   static SEEN: RefCell<Seen> = RefCell::default();
   static HOOKS: RefCell<Option<Hooks>> = const { RefCell::new(None) };
   static BOTS: Counter<bool> = const { Counter::new(false) };
   static STIR: Counter<u64> = const { Counter::new(0) };
   static RESTORING: RefCell<Option<String>> = const { RefCell::new(None) };
}

fn learn(channel: u64, person: u64, bot: bool) {
   SEEN.with_borrow_mut(|seen| {
      if seen.people.len() >= MOST_CHANNELS && !seen.people.contains_key(&channel) {
         seen.people.clear();
         seen.loaded.clear();
      }
      if bot {
         seen.bots.insert(person);
      }
      let list = seen.people.entry(channel).or_default();
      list.retain(|known| *known != person);
      list.push_front(person);
      list.truncate(PER_CHANNEL);
   });
}

fn cell_id(cell: Option<&Cell>) -> Option<u64> {
   match cell? {
      Cell::Text(text) => text.trim().parse().ok(),
      Cell::Integer(number) => u64::try_from(*number).ok(),
      Cell::Blob(bytes) => std::str::from_utf8(bytes).ok()?.trim().parse().ok(),
      _ => None,
   }
}

fn truthy(cell: Option<&Cell>) -> bool {
   matches!(cell, Some(Cell::Integer(1))) || matches!(cell, Some(Cell::Text(text)) if text == "true" || text == "1")
}

async fn load(channel: u64) {
   let query = "SELECT json_extract(CAST(v AS TEXT), '$.author.id'), json_extract(CAST(v AS TEXT), '$.author.bot') \
                FROM messages WHERE k LIKE ? ORDER BY k ASC";
   match sql(query.to_owned(), vec![format!("{channel:020}:%")]).await {
      Ok(found) => {
         for row in &found.rows {
            if let Some(person) = cell_id(row.first()) {
               learn(channel, person, truthy(row.get(1)));
            }
         }
      },
      Err(err) => write(Level::Debug, &format!("at-someone: reading messages: {err}")),
   }
   let recipients = "SELECT json_extract(CAST(v AS TEXT), '$.recipient_ids') FROM channels WHERE k LIKE ? LIMIT 1";
   if let Ok(found) = sql(recipients.to_owned(), vec![format!("%:{channel:020}")]).await
      && let Some(Cell::Text(list)) = found.rows.first().and_then(|row| row.first())
      && let Some(list) = Value::parse(list)
   {
      for person in list.items() {
         let id = person.text().and_then(|text| text.parse().ok()).or_else(|| person.unsigned());
         if let Some(id) = id {
            SEEN.with_borrow_mut(|seen| {
               let known = seen.people.entry(channel).or_default();
               if !known.contains(&id) {
                  known.push_back(id);
               }
            });
         }
      }
   }
   SEEN.with_borrow_mut(|seen| {
      seen.loading.remove(&channel);
      seen.loaded.insert(channel);
   });
}

fn load_soon(channel: u64) {
   let start = SEEN.with_borrow_mut(|seen| !seen.loaded.contains(&channel) && seen.loading.insert(channel));
   if start {
      defer(LOAD, channel);
   }
}

fn mentions_trigger(text: &str) -> bool {
   text.to_lowercase().contains(TRIGGER)
}

fn candidates(channel: u64) -> Vec<u64> {
   let me = current_user();
   let bots = BOTS.get();
   SEEN.with_borrow(|seen| {
      seen.people
         .get(&channel)
         .map(|list| {
            list.iter()
               .copied()
               .filter(|person| Some(*person) != me && (bots || !seen.bots.contains(person)))
               .collect()
         })
         .unwrap_or_default()
   })
}

fn replaced(text: &str, mut pool: Vec<u64>) -> String {
   let stir = STIR.get().wrapping_add(0x2545_F491_4F6C_DD1D);
   STIR.set(stir);
   let mut dice = Dice::new(now() ^ stir);
   let lower = text.to_lowercase();
   let mut out = String::with_capacity(text.len() + 16);
   let mut last = 0;
   let mut start = 0;
   while let Some(found) = lower[start..].find(TRIGGER) {
      let at = start + found;
      let end = at + TRIGGER.len();
      let before = lower[..at].chars().last();
      let after = lower[end..].chars().next();
      let alone = before.is_none_or(|letter| !letter.is_alphanumeric())
         && after.is_none_or(|letter| !letter.is_alphanumeric() && letter != '_');
      if alone && !pool.is_empty() {
         let index = usize::try_from(dice.below(pool.len() as u64)).unwrap_or(0);
         let person = if pool.len() > 1 { pool.swap_remove(index) } else { pool[0] };
         out.push_str(&text[last..at]);
         out.push_str(&format!("<@{person}>"));
         last = end;
      }
      start = end;
   }
   out.push_str(&text[last..]);
   out
}

struct AtSomeone;

#[velacord_sdk::plugin(
   grants: [gateway, messages],
   settings: Options,
   description: "Turns @someone in your messages into a mention of a random person who chats in that channel",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for AtSomeone {
   async fn init() -> Result<(), String> {
      BOTS.set(Options::load().bots);
      let keys = hook_keys(0)
         .inspect_err(|err| write(Level::Info, &format!("at-someone: no key hook: {}", err.name())))
         .ok();
      let created = subscribe(0, Event::MessageCreate.name(), Filter {
         channel: None,
         guild:   None,
         author:  None,
      })
      .inspect_err(|err| write(Level::Info, &format!("at-someone: no message events: {err:?}")))
      .ok();
      HOOKS.set(Some(Hooks {
         _send: hook_send(0),
         _keys: keys,
         _created: created,
      }));
      Ok(())
   }

   fn composer_key(_tag: u32, _key: Keystroke, place: Place) -> KeyVerdict {
      if let Some(channel) = place.channel {
         load_soon(channel);
      }
      KeyVerdict::Keep
   }

   async fn deferred(tag: u32, channel: u64) {
      match tag {
         LOAD => load(channel).await,
         RESTORE => {
            sleep(RESTORE_DELAY_MS).await;
            if let Some(text) = RESTORING.take()
               && insert_composer(&text).is_err()
            {
               copy(&text);
               toast("Your message is copied, paste it back to try again");
            }
         },
         _ => {},
      }
   }

   async fn gateway_event(_tag: u32, payload: &Payload) {
      let (Some(channel), Some(author)) = (payload.channel(), payload.author()) else {
         return;
      };
      let bot = payload
         .json()
         .get("author")
         .and_then(|author| author.get("bot"))
         .and_then(|bot| bot.boolean())
         .unwrap_or(false);
      learn(channel, author, bot);
   }

   fn send(_tag: u32, text: String, place: Place) -> Verdict {
      if !mentions_trigger(&text) || text.starts_with('/') {
         return Verdict::Keep;
      }
      let Some(channel) = place.channel else {
         return Verdict::Keep;
      };
      let pool = candidates(channel);
      if pool.is_empty() {
         load_soon(channel);
         toast("Nobody to pick here yet. Wait for someone to chat, then try again");
         RESTORING.set(Some(text));
         defer(RESTORE, 0);
         return Verdict::Drop;
      }
      let result = replaced(&text, pool);
      if result == text { Verdict::Keep } else { Verdict::Replace(result) }
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      BOTS.set(options.bots);
   }
}
