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

use velacord_sdk::{
   Spot,
   Tree,
   Verdict,
   app::{
      self,
      Level,
   },
   events::{
      self,
      Event,
      Heard,
      Listener,
      Only,
   },
   past::{
      self,
      Cell,
   },
   screen,
   typing::{
      self,
      Moment,
      Stroke,
   },
};

use crate::words::Dice;

const LOAD: u32 = 1;
const RESTORE: u32 = 2;
const RESTORE_DELAY_MS: u32 = 300;
const PER_CHANNEL: usize = 60;
const MOST_CHANNELS: usize = 300;
const TRIGGER: &str = "@someone";

#[derive(Clone, velacord_sdk::Options)]
struct Options {
   #[option(key = "bots", title = "Bots can be picked too", usual = false)]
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
   _send:    typing::Watch,
   _keys:    Option<typing::Watch>,
   _created: Option<Listener>,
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
      Cell::Whole(number) => u64::try_from(*number).ok(),
      Cell::Bytes(bytes) => std::str::from_utf8(bytes).ok()?.trim().parse().ok(),
      _ => None,
   }
}

fn truthy(cell: Option<&Cell>) -> bool {
   matches!(cell, Some(Cell::Whole(1)))
      || matches!(cell, Some(Cell::Text(text)) if text == "true" || text == "1")
}

async fn load(channel: u64) {
   let query = "SELECT json_extract(CAST(v AS TEXT), '$.author.id'), json_extract(CAST(v AS TEXT), '$.author.bot') \
                FROM messages WHERE k LIKE ? ORDER BY k ASC";
   match past::ask(query.to_owned(), vec![format!("{channel:020}:%")]).await {
      Ok(found) => {
         for row in &found.rows {
            if let Some(person) = cell_id(row.first()) {
               learn(channel, person, truthy(row.get(1)));
            }
         }
      },
      Err(err) => {
         app::log(
            Level::Debug,
            &format!("at-someone: reading messages: {err}"),
         )
      },
   }
   let recipients = "SELECT json_extract(CAST(v AS TEXT), '$.recipient_ids') FROM channels WHERE k LIKE ? LIMIT 1";
   if let Ok(found) = past::ask(recipients.to_owned(), vec![format!("%:{channel:020}")]).await
      && let Some(Cell::Text(list)) = found.rows.first().and_then(|row| row.first())
      && let Some(list) = Tree::parse(list)
   {
      for person in list.items() {
         let id = person
            .as_text()
            .and_then(|text| text.parse().ok())
            .or_else(|| person.as_id());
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
   let start =
      SEEN.with_borrow_mut(|seen| !seen.loaded.contains(&channel) && seen.loading.insert(channel));
   if start {
      app::later(LOAD, channel);
   }
}

fn mentions_trigger(text: &str) -> bool {
   text.to_lowercase().contains(TRIGGER)
}

fn candidates(channel: u64) -> Vec<u64> {
   let me = app::me();
   let bots = BOTS.get();
   SEEN.with_borrow(|seen| {
      seen
         .people
         .get(&channel)
         .map(|list| {
            list
               .iter()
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
   let mut dice = Dice::new(app::clock() ^ stir);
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
         let person = if pool.len() > 1 {
            pool.swap_remove(index)
         } else {
            pool[0]
         };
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
   options: Options,
   description: "Turns @someone in your messages into a mention of a random person who chats in that channel",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for AtSomeone {
   async fn start() -> Result<(), String> {
      BOTS.set(Options::load().bots);
      let keys = typing::follow(0u32, Moment::Key)
         .inspect_err(|err| app::note(&format!("at-someone: no key hook: {}", err.name())))
         .ok();
      let created = events::listen(0u32, Event::MessageCreate, Only::ALL)
         .inspect_err(|err| app::note(&format!("at-someone: no message events: {err:?}")))
         .ok();
      HOOKS.set(Some(Hooks {
         _send:    typing::follow(0u32, Moment::Send)?,
         _keys:    keys,
         _created: created,
      }));
      Ok(())
   }

   fn before_key(_tag: u32, _key: Stroke, place: Spot) -> Verdict {
      if let Some(channel) = place.channel {
         load_soon(channel);
      }
      Verdict::Keep
   }

   async fn later(tag: u32, channel: u64) {
      match tag {
         LOAD => load(channel).await,
         RESTORE => {
            app::sleep(RESTORE_DELAY_MS).await;
            if let Some(text) = RESTORING.take()
               && screen::write(&text).is_err()
            {
               screen::copy(&text);
               screen::toast("Your message is copied, paste it back to try again");
            }
         },
         _ => {},
      }
   }

   async fn heard(_tag: u32, payload: &Heard) {
      let (Some(channel), Some(author)) = (payload.channel(), payload.author()) else {
         return;
      };
      let bot = payload.truth("author/bot").unwrap_or(false);
      learn(channel, author, bot);
   }

   fn before_send(_tag: u32, text: String, place: Spot) -> Verdict {
      if !mentions_trigger(&text) || text.starts_with('/') {
         return Verdict::Keep;
      }
      let Some(channel) = place.channel else {
         return Verdict::Keep;
      };
      let pool = candidates(channel);
      if pool.is_empty() {
         load_soon(channel);
         screen::toast("Nobody to pick here yet. Wait for someone to chat, then try again");
         RESTORING.set(Some(text));
         app::later(RESTORE, 0);
         return Verdict::Drop;
      }
      let result = replaced(&text, pool);
      if result == text {
         Verdict::Keep
      } else {
         Verdict::Swap(result)
      }
   }

   async fn changed(_key: OptionsKey, options: Options) {
      BOTS.set(options.bots);
   }
}
