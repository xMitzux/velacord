use std::collections::{
   BTreeMap,
   HashMap,
   VecDeque,
};

use velacord_sdk::{
   Hold,
   app,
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
};

const REFRESH_EVERY_MS: u32 = 20_000;
const ONE_MINUTE: u64 = 60_000;
const MOST_COUNTED: usize = 999;
const MOST_MARKS: usize = 5_000;
const FLAME_ORANGE: u32 = 0xFFFF_7A45;

impl Window {
   const fn minutes(self) -> u64 {
      match self {
         Self::Five => 5,
         Self::Ten => 10,
         Self::Thirty => 30,
      }
   }
}

impl Threshold {
   const fn messages(self) -> usize {
      match self {
         Self::Five => 5,
         Self::Ten => 10,
         Self::Fifteen => 15,
         Self::TwentyFive => 25,
         Self::Fifty => 50,
      }
   }
}

velacord_sdk::options! {
   window = one_of Window {
      Five as "5" "5 minutes",
      *Ten as "10" "10 minutes",
      Thirty as "30" "30 minutes",
   },
      "Count messages from the last",
      "How far back messages count toward a busy channel";

   threshold = one_of Threshold {
      Five as "5" "5 messages",
      Ten as "10" "10 messages",
      *Fifteen as "15" "15 messages",
      TwentyFive as "25" "25 messages",
      Fifty as "50" "50 messages",
   },
      "Busy from",
      "How many messages in that time make a channel busy";
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Created,
   Refresh,
}

#[derive(Default)]
struct State {
   seen:      HashMap<u64, VecDeque<u64>>,
   window_ms: u64,
   threshold: usize,
   rules:     Option<RuleSet>,
   shown:     Vec<(u64, String)>,
}

velacord_sdk::memory! {
   STATE: State;
   ROUND: Cell<u64>;
}

fn counted(payload: &Heard) {
   if payload.guild().is_none() {
      return;
   }
   let Some(channel) = payload.channel() else {
      return;
   };
   let at = app::clock();
   STATE.with_borrow_mut(|state| {
      let times = state.seen.entry(channel).or_default();
      times.push_back(at);
      if times.len() > MOST_COUNTED {
         times.pop_front();
      }
   });
}

fn refresh() {
   let oldest = app::clock();
   STATE.with_borrow_mut(|state| {
      let oldest = oldest.saturating_sub(state.window_ms);
      state.seen.retain(|_, times| {
         while times.front().is_some_and(|at| *at < oldest) {
            times.pop_front();
         }
         !times.is_empty()
      });
      let Some(rules) = state.rules.as_ref() else {
         return;
      };
      let wanted = state
         .seen
         .iter()
         .filter(|(_, times)| times.len() >= state.threshold)
         .map(|(channel, times)| (*channel, format!("🔥 {}", times.len())))
         .collect::<BTreeMap<_, _>>()
         .into_iter()
         .take(MOST_MARKS)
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
               color: Some(FLAME_ORANGE),
            }
         })
         .collect::<Vec<_>>();
      match rules.label(&marks) {
         Ok(()) => state.shown = wanted,
         Err(err) => app::warn(&format!("marking busy channels: {}", err.name())),
      }
   });
}

fn take_options(options: &Options) {
   STATE.with_borrow_mut(|state| {
      state.window_ms = options.window.minutes() * ONE_MINUTE;
      state.threshold = options.threshold.messages();
   });
}

struct BusyChannels;

#[velacord_sdk::plugin(
   platform: "desktop",
   options: Options,
   tags: Hook,
   description: "Shows a flame and the message count next to channels that are busy right now",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for BusyChannels {
   async fn start() -> Result<(), String> {
      if !lists::powers(Which::Channels).mark {
         app::note("this Discord build cannot label the channel list");
         return Ok(());
      }
      let list_rules = lists::rules(Which::Channels).map_err(|err| err.name().to_owned())?;
      let all = Only::ALL;
      events::listen(Hook::Created, Event::MessageCreate, all).needed("no message events")?;
      take_options(&Options::load());
      STATE.with_borrow_mut(|state| {
         state.rules = Some(list_rules);
         state.shown.clear();
      });
      let round = ROUND.get() + 1;
      ROUND.set(round);
      app::later(Hook::Refresh, round);
      Ok(())
   }

   async fn later(tag: Hook, id: u64) {
      if tag != Hook::Refresh {
         return;
      }
      while ROUND.get() == id {
         app::sleep(REFRESH_EVERY_MS).await;
         refresh();
      }
   }

   async fn changed(_key: OptionsKey, options: Options) {
      take_options(&options);
      refresh();
   }

   async fn heard(tag: Hook, payload: &Heard) {
      if tag == Hook::Created {
         counted(payload);
      }
   }
}
