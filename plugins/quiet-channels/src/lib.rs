use std::collections::BTreeMap;

use velacord_sdk::{
   Hold,
   app,
   clock,
   events,
   events::{
      Event,
      Heard,
      Only,
   },
   lists,
   lists::{
      Label,
      RuleSet,
      Which,
   },
   past,
   screen,
};

const ONE_DAY: u64 = 86_400_000;
const LOOK_EVERY_MS: u32 = 2_000;
const REFRESH_EVERY_MS: u64 = 60_000;
const QUIET_GREY: u32 = 0xFF94_9BA4;
const TEXT_LIKE: [u64; 4] = [0, 5, 15, 16];

impl Quiet {
   const fn days(self) -> u64 {
      match self {
         Self::Week => 7,
         Self::Month => 30,
         Self::Quarter => 90,
      }
   }
}

velacord_sdk::options! {
   quiet = one_of Quiet {
      Week as "7" "1 week",
      *Month as "30" "30 days",
      Quarter as "90" "90 days",
   },
      "Quiet after",
      "Mark channels where nobody wrote for at least this long";
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Watch,
   Created,
}

#[derive(Default)]
struct State {
   rules:      Option<RuleSet>,
   server:     Option<u64>,
   checked_at: u64,
   days:       u64,
   quiet:      BTreeMap<u64, String>,
   shown:      Vec<(u64, String)>,
}

velacord_sdk::memory! {
   STATE: State;
   ROUND: Cell<u64>;
}

fn age(days: u64) -> String {
   match days {
      0..14 => format!("💤 {days}d"),
      14..60 => format!("💤 {}w", days / 7),
      60..365 => format!("💤 {}mo", days / 30),
      _ => format!("💤 {}y", days / 365),
   }
}

async fn quiet_channels(server: u64, days: u64) -> BTreeMap<u64, String> {
   let query = "SELECT substr(k, 22), json_extract(CAST(v AS TEXT), '$.type'), \
                json_extract(CAST(v AS TEXT), '$.last_message_id') FROM channels WHERE k > ? AND \
                k < ?";
   let rows = match past::ask(query.to_owned(), vec![
      format!("{server:020}:"),
      format!("{server:020};"),
   ])
   .await
   {
      Ok(rows) => rows,
      Err(err) => {
         app::warn(&format!("reading channels: {err}"));
         return BTreeMap::new();
      },
   };
   let at = app::clock();
   rows
      .rows
      .iter()
      .filter_map(|row| {
         let channel = row.id(0)?;
         let kind = row.id(1)?;
         let last = row.id(2)?;
         let silent_days = at.saturating_sub(clock::made(last)) / ONE_DAY;
         (TEXT_LIKE.contains(&kind) && silent_days >= days).then(|| (channel, age(silent_days)))
      })
      .collect()
}

fn publish() {
   STATE.with_borrow_mut(|state| {
      let Some(rules) = state.rules.as_ref() else {
         return;
      };
      let wanted = state
         .quiet
         .iter()
         .map(|(channel, text)| (*channel, text.clone()))
         .collect::<Vec<_>>();
      if wanted == state.shown {
         return;
      }
      let marks = wanted
         .iter()
         .map(|(channel, text)| {
            Label {
               about: *channel,
               text:  text.clone(),
               color: Some(QUIET_GREY),
            }
         })
         .collect::<Vec<_>>();
      match rules.label(&marks) {
         Ok(()) => state.shown = wanted,
         Err(err) => app::warn(&format!("marking quiet channels: {}", err.name())),
      }
   });
}

async fn look() {
   let server = screen::here().guild;
   let at = app::clock();
   let (due, days) = STATE.with_borrow(|state| {
      (
         state.server != server || at.saturating_sub(state.checked_at) >= REFRESH_EVERY_MS,
         state.days,
      )
   });
   if !due {
      return;
   }
   STATE.with_borrow_mut(|state| {
      state.server = server;
      state.checked_at = at;
   });
   let quiet = match server {
      Some(server) => quiet_channels(server, days).await,
      None => BTreeMap::new(),
   };
   let still_open = STATE.with_borrow_mut(|state| {
      let same = state.server == server;
      if same {
         state.quiet = quiet;
      }
      same
   });
   if still_open {
      publish();
   }
}

fn woke_up(payload: &Heard) {
   let Some(channel) = payload.channel() else {
      return;
   };
   let removed = STATE.with_borrow_mut(|state| state.quiet.remove(&channel).is_some());
   if removed {
      publish();
   }
}

struct QuietChannels;

#[velacord_sdk::plugin(
   platform: "desktop",
   options: Options,
   tags: Hook,
   description: "Shows how long it has been quiet next to channels in the open server where nobody wrote for a while",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for QuietChannels {
   async fn start() -> Result<(), String> {
      if !lists::powers(Which::Channels).mark {
         app::note("this Discord build cannot label the channel list");
         return Ok(());
      }
      let list_rules = lists::rules(Which::Channels).map_err(|err| err.name().to_owned())?;
      let all = Only::ALL;
      events::listen(Hook::Created, Event::MessageCreate, all).offer("no message events");
      let days = Options::load().quiet.days();
      STATE.with_borrow_mut(|state| {
         state.rules = Some(list_rules);
         state.days = days;
         state.server = None;
         state.checked_at = 0;
         state.quiet.clear();
         state.shown.clear();
      });
      let round = ROUND.get() + 1;
      ROUND.set(round);
      app::later(Hook::Watch, round);
      Ok(())
   }

   async fn later(tag: Hook, id: u64) {
      if tag != Hook::Watch {
         return;
      }
      while ROUND.get() == id {
         look().await;
         screen::moved(LOOK_EVERY_MS).await;
      }
   }

   async fn changed(_key: OptionsKey, options: Options) {
      STATE.with_borrow_mut(|state| {
         state.days = options.quiet.days();
         state.checked_at = 0;
      });
      look().await;
   }

   async fn heard(tag: Hook, payload: &Heard) {
      if tag == Hook::Created {
         woke_up(payload);
      }
   }
}
