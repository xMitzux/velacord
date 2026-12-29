use std::{
   cell::{
      Cell as Counter,
      RefCell,
   },
   collections::HashMap,
};

use velacord_sdk::{
   app,
   events::{
      self,
      Event,
      Heard,
      Listener,
      Only,
   },
   lists::{
      self,
      Label,
      RuleSet,
      Which,
   },
   past::{
      self,
      Cell,
   },
};

const DISCORD_EPOCH_MS: u64 = 1_420_070_400_000;
const HOUR_MS: u64 = 3_600_000;
const CHECK_EVERY_MS: u32 = 300_000;
const GHOST: &str = "👻";
const DM_KEYS: &str = "00000000000000000000:%";

#[derive(Clone, Copy, Default, PartialEq, Eq, velacord_sdk::Offers)]
enum Wait {
   #[offer(value = "1", label = "1 hour")]
   Hour,
   #[default]
   #[offer(value = "12", label = "12 hours")]
   HalfDay,
   #[offer(value = "24", label = "1 day")]
   Day,
   #[offer(value = "72", label = "3 days")]
   ThreeDays,
}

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

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "wait",
      title = "Show the ghost after",
      about = "How long a message can stay unanswered before the ghost appears",
      usual = Wait::HalfDay
   )]
   wait: Wait,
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
   hooks:  Vec<Listener>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
   static ROUND: Counter<u64> = const { Counter::new(0) };
}

fn cell_id(cell: Option<&Cell>) -> Option<u64> {
   match cell? {
      Cell::Text(text) => text.trim().parse().ok(),
      Cell::Whole(number) => u64::try_from(*number).ok(),
      Cell::Bytes(bytes) => std::str::from_utf8(bytes).ok()?.trim().parse().ok(),
      _ => None,
   }
}

async fn direct_messages() -> HashMap<u64, u64> {
   let query = "SELECT substr(k, 22), json_extract(CAST(v AS TEXT), '$.recipient_ids[0]') FROM \
                channels WHERE k LIKE ? AND json_extract(CAST(v AS TEXT), '$.type') = 1";
   match past::ask(query.to_owned(), vec![DM_KEYS.to_owned()]).await {
      Ok(rows) => {
         rows
            .rows
            .iter()
            .filter_map(|row| Some((cell_id(row.first())?, cell_id(row.get(1))?)))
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
               let author = cell_id(row.get(2));
               let theirs = author.is_some() && author != me;
               Some((cell_id(row.first())?, (cell_id(row.get(1))?, theirs)))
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
            let sent = (message >> 22) + DISCORD_EPOCH_MS;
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
      let all = Only::ALL;
      let mut hooks = Vec::new();
      for (hook, event) in [
         (Hook::Created, Event::MessageCreate),
         (Hook::Ready, Event::Ready),
      ] {
         match events::listen(hook, event, all) {
            Ok(subscription) => hooks.push(subscription),
            Err(err) => app::warn(&format!("no {} events: {err:?}", event.name())),
         }
      }
      let wait = Options::load().wait.hours();
      STATE.with_borrow_mut(|state| {
         state.rules = Some(list_rules);
         state.hooks = hooks;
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
      match tag {
         Hook::Created => arrived(payload).await,
         Hook::Ready => reload().await,
         Hook::Tick => {},
      }
   }
}
