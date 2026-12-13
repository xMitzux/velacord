use std::{
   cell::{
      Cell as Counter,
      RefCell,
   },
   collections::{
      BTreeMap,
      HashMap,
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
   host::{
      defer,
      now,
      sleep,
   },
   lists::{
      Mark,
      Marked,
      Rules,
      SideList,
      abilities,
      rules_for,
   },
   log::{
      Level,
      write,
   },
};
use velacord_sdk::Event;

const REFRESH_EVERY_MS: u32 = 20_000;
const MINUTE_MS: u64 = 60_000;
const MOST_COUNTED: usize = 999;
const MOST_MARKS: usize = 5_000;
const FLAME_ORANGE: u32 = 0xFFFF_7A45;

#[derive(Clone, Copy, Default, PartialEq, Eq, velacord_sdk::Choice)]
enum Window {
   #[choice(value = "5", label = "5 minutes")]
   Five,
   #[default]
   #[choice(value = "10", label = "10 minutes")]
   Ten,
   #[choice(value = "30", label = "30 minutes")]
   Thirty,
}

impl Window {
   const fn minutes(self) -> u64 {
      match self {
         Self::Five => 5,
         Self::Ten => 10,
         Self::Thirty => 30,
      }
   }
}

#[derive(Clone, Copy, Default, PartialEq, Eq, velacord_sdk::Choice)]
enum Threshold {
   #[choice(value = "5", label = "5 messages")]
   Five,
   #[choice(value = "10", label = "10 messages")]
   Ten,
   #[default]
   #[choice(value = "15", label = "15 messages")]
   Fifteen,
   #[choice(value = "25", label = "25 messages")]
   TwentyFive,
   #[choice(value = "50", label = "50 messages")]
   Fifty,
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

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "window",
      title = "Count messages from the last",
      description = "How far back messages count toward a busy channel",
      default = Window::Ten
   )]
   window:    Window,
   #[setting(
      key = "threshold",
      title = "Busy from",
      description = "How many messages in that time make a channel busy",
      default = Threshold::Fifteen
   )]
   threshold: Threshold,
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
   rules:     Option<Rules>,
   shown:     Vec<(u64, String)>,
   hooks:     Vec<Subscription>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
   static ROUND: Counter<u64> = const { Counter::new(0) };
}

fn counted(payload: &Payload) {
   if payload.guild().is_none() {
      return;
   }
   let Some(channel) = payload.channel() else {
      return;
   };
   let at = now();
   STATE.with_borrow_mut(|state| {
      let times = state.seen.entry(channel).or_default();
      times.push_back(at);
      if times.len() > MOST_COUNTED {
         times.pop_front();
      }
   });
}

fn refresh() {
   let oldest = now();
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
            Marked {
               id:   *channel,
               mark: Mark {
                  text:  text.clone(),
                  color: Some(FLAME_ORANGE),
               },
            }
         })
         .collect::<Vec<_>>();
      match rules.mark(&marks) {
         Ok(()) => state.shown = wanted,
         Err(err) => write(Level::Warn, &format!("marking busy channels: {}", err.name())),
      }
   });
}

fn take_options(options: &Options) {
   STATE.with_borrow_mut(|state| {
      state.window_ms = options.window.minutes() * MINUTE_MS;
      state.threshold = options.threshold.messages();
   });
}

struct BusyChannels;

#[velacord_sdk::plugin(
   platform: "desktop",
   grants: [gateway],
   settings: Options,
   tags: Hook,
   description: "Shows a flame and the message count next to channels that are busy right now",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for BusyChannels {
   async fn init() -> Result<(), String> {
      if !abilities(SideList::Channels).mark {
         write(Level::Info, "this Discord build cannot label the channel list");
         return Ok(());
      }
      let list_rules = rules_for(SideList::Channels).map_err(|err| err.name().to_owned())?;
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let hooks = subscribe(Hook::Created.into(), Event::MessageCreate.name(), all)
         .map_err(|err| format!("no message events: {err:?}"))?;
      take_options(&Options::load());
      STATE.with_borrow_mut(|state| {
         state.rules = Some(list_rules);
         state.hooks = vec![hooks];
         state.shown.clear();
      });
      let round = ROUND.get() + 1;
      ROUND.set(round);
      defer(Hook::Refresh.into(), round);
      Ok(())
   }

   async fn deferred(tag: Hook, id: u64) {
      if tag != Hook::Refresh {
         return;
      }
      while ROUND.get() == id {
         sleep(REFRESH_EVERY_MS).await;
         refresh();
      }
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      take_options(&options);
      refresh();
   }

   async fn gateway_event(tag: Hook, payload: &Payload) {
      if tag == Hook::Created {
         counted(payload);
      }
   }
}
