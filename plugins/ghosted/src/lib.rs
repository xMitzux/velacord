use std::collections::HashMap;

use velacord_sdk::{
   app,
   clock,
   events,
   events::{
      Event,
      Heard,
   },
   lists,
   lists::{
      Label,
      RuleSet,
      Which,
   },
   past,
};

const HOUR_MS: u64 = 3_600_000;
const CHECK_EVERY_MS: u32 = 300_000;
const GHOST: &str = "👻";
const DM_KEYS: &str = "00000000000000000000:%";

impl Wait {
   const fn hours(self) -> u64 {
      match self {
         Self::Hour => 1,
         Self::HalfDay => 12,
         Self::Day => 24,
         Self::ThreeDays => 72,
      }
   }
}

velacord_sdk::options! {
   wait = one_of Wait {
      Hour as "1" "1 hour",
      *HalfDay as "12" "12 hours",
      Day as "24" "1 day",
      ThreeDays as "72" "3 days",
   },
      "Show the ghost after",
      "How long a message can stay unanswered before the ghost appears";
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Created,
   Ready,
   Tick,
}

#[derive(Default)]
struct State {
   people: HashMap<u64, u64>,
   last:   HashMap<u64, (u64, bool)>,
   wait:   u64,
   rules:  Option<RuleSet>,
}

velacord_sdk::memory! {
   STATE: State;
   ROUND: Cell<u64>;
}

async fn direct_messages() -> HashMap<u64, u64> {
   let query = "SELECT substr(k, 22), json_extract(CAST(v AS TEXT), '$.recipient_ids[0]') FROM \
                channels WHERE k LIKE ? AND json_extract(CAST(v AS TEXT), '$.type') = 1";
   match past::ask(query.to_owned(), vec![DM_KEYS.to_owned()]).await {
      Ok(rows) => {
         rows
            .rows
            .iter()
            .filter_map(|row| Some((row.id(0)?, row.id(1)?)))
            .collect()
      },
      Err(err) => {
         app::warn(&format!("reading direct messages: {err}"));
         HashMap::new()
      },
   }
}

async fn last_messages(me: Option<u64>) -> HashMap<u64, (u64, bool)> {
   let query = "SELECT substr(m.k, 1, 20), substr(m.k, 22), json_extract(CAST(m.v AS TEXT), \
                '$.author.id') FROM messages m JOIN (SELECT MAX(k) AS newest FROM messages GROUP \
                BY substr(k, 1, 20)) last ON m.k = last.newest";
   match past::ask(query.to_owned(), Vec::new()).await {
      Ok(rows) => {
         rows
            .rows
            .iter()
            .filter_map(|row| {
               let author = row.id(2);
               let theirs = author.is_some() && author != me;
               Some((row.id(0)?, (row.id(1)?, theirs)))
            })
            .collect()
      },
      Err(err) => {
         app::warn(&format!("reading the last messages: {err}"));
         HashMap::new()
      },
   }
}

fn publish() {
   let at = app::clock();
   STATE.with_borrow(|state| {
      let Some(rules) = state.rules.as_ref() else {
         return;
      };
      let marks = state
         .people
         .iter()
         .filter_map(|(channel, user)| {
            let &(message, theirs) = state.last.get(channel)?;
            let sent = clock::made(message);
            (theirs && at.saturating_sub(sent) >= state.wait * HOUR_MS).then(|| {
               Label {
                  about: *user,
                  text:  GHOST.to_owned(),
                  color: None,
               }
            })
         })
         .collect::<Vec<_>>();
      if let Err(err) = rules.label(&marks) {
         app::warn(&format!("showing ghosts: {}", err.name()));
      }
   });
}

async fn reload() {
   let me = app::me();
   let people = direct_messages().await;
   let mut last = last_messages(me).await;
   last.retain(|channel, _| people.contains_key(channel));
   STATE.with_borrow_mut(|state| {
      state.people = people;
      state.last = last;
   });
   publish();
}

async fn arrived(payload: &Heard) {
   if payload.guild().is_some() {
      return;
   }
   let (Some(channel), Some(message)) = (payload.channel(), payload.id("id")) else {
      return;
   };
   if !STATE.with_borrow(|state| state.people.contains_key(&channel)) {
      let people = direct_messages().await;
      if !people.contains_key(&channel) {
         return;
      }
      STATE.with_borrow_mut(|state| state.people = people);
   }
   let theirs = payload.author().is_some() && payload.author() != app::me();
   STATE.with_borrow_mut(|state| {
      state.last.insert(channel, (message, theirs));
   });
   publish();
}

struct Ghosted;

#[velacord_sdk::plugin(
   platform: "desktop",
   options: Options,
   tags: Hook,
   description: "A little ghost appears next to people in your DM list whose messages you have not answered",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for Ghosted {
   async fn start() -> Result<(), String> {
      if !lists::powers(Which::Chats).mark {
         app::note("this Discord build cannot label the DM list");
         return Ok(());
      }
      let list_rules = lists::rules(Which::Chats).map_err(|err| err.name().to_owned())?;
      events::watch([
         (Hook::Created, Event::MessageCreate),
         (Hook::Ready, Event::Ready),
      ]);
      let wait = Options::load().wait.hours();
      STATE.with_borrow_mut(|state| {
         state.rules = Some(list_rules);
         state.wait = wait;
      });
      reload().await;
      let round = ROUND.get() + 1;
      ROUND.set(round);
      app::later(Hook::Tick, round);
      Ok(())
   }

   async fn later(tag: Hook, id: u64) {
      if tag != Hook::Tick {
         return;
      }
      while ROUND.get() == id {
         app::sleep(CHECK_EVERY_MS).await;
         publish();
      }
   }

   async fn changed(_key: OptionsKey, options: Options) {
      STATE.with_borrow_mut(|state| state.wait = options.wait.hours());
      publish();
   }

   async fn heard(tag: Hook, payload: &Heard) {
      if tag == Hook::Created {
         arrived(payload).await;
      } else {
         reload().await;
      }
   }
}
