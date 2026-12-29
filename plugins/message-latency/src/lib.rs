use std::{
   cell::RefCell,
   collections::{
      HashMap,
      VecDeque,
   },
};

use velacord_sdk::{
   Message,
   events::{
      self,
      Event,
      Heard,
      Listener,
      Only,
   },
   marks::{
      self,
      Art,
      Drawing,
      Marker,
      Piece,
      Place,
      Symbol,
   },
};

const MOST_KEPT: usize = 4096;
const SNOWFLAKE_TIME_BITS: u32 = 22;
const LONGEST_MS: u64 = 24 * 60 * 60 * 1000;
const YELLOW_FROM_MS: u64 = 5_000;
const RED_FROM_MS: u64 = 30_000;
const GREY: u32 = 0xFF8E_939C;
const YELLOW: u32 = 0xFFE0_A92E;
const RED: u32 = 0xFFE2_4B4B;
const CLOCK_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="9"/><polyline points="12,7 12,12 15.5,14"/></svg>"##;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Arrived,
   Clock,
   Delay,
}

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "threshold",
      title = "Threshold",
      about = "How many seconds a message has to take before it gets a clock",
      usual = 2.0
   )]
   threshold: f64,
   #[option(
      key = "showBots",
      title = "Mark bots",
      about = "Bots get a clock too, if their message says when it was sent",
      usual = false
   )]
   show_bots: bool,
}

#[derive(Clone, Copy)]
struct Trip {
   ms:  u64,
   bot: bool,
}

#[derive(Default)]
struct State {
   trips:        HashMap<u64, Trip>,
   order:        VecDeque<u64>,
   threshold_ms: u64,
   show_bots:    bool,
   decorators:   Vec<Marker>,
   subscription: Option<Listener>,
}

impl State {
   fn redraw(&self, message: Option<u64>) {
      for decorator in &self.decorators {
         decorator.refresh(message);
      }
   }

   fn remember(&mut self, message: u64, trip: Trip) {
      if self.trips.insert(message, trip).is_none() {
         self.order.push_back(message);
      }
      if self.order.len() > MOST_KEPT
         && let Some(oldest) = self.order.pop_front()
      {
         self.trips.remove(&oldest);
      }
      self.redraw(Some(message));
   }

   fn slow_trip(&self, message: u64) -> Option<u64> {
      self
         .trips
         .get(&message)
         .filter(|trip| trip.ms >= self.threshold_ms)
         .filter(|trip| self.show_bots || !trip.bot)
         .map(|trip| trip.ms)
   }
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn apply(options: &Options) {
   STATE.with_borrow_mut(|state| {
      state.threshold_ms = (options.threshold.max(0.0) * 1000.0) as u64;
      state.show_bots = options.show_bots;
      state.redraw(None);
   });
}

fn trip_of(message: &Message) -> Option<(u64, Trip)> {
   let id = message.id("id")?;
   let nonce = message.text("nonce")?.parse::<u64>().ok()?;
   let started = nonce >> SNOWFLAKE_TIME_BITS;
   let arrived = id >> SNOWFLAKE_TIME_BITS;
   let ms = arrived
      .checked_sub(started)
      .filter(|ms| *ms <= LONGEST_MS)?;
   let bot = message.by_bot();
   Some((id, Trip { ms, bot }))
}

const fn color_of(ms: u64) -> u32 {
   if ms >= RED_FROM_MS {
      RED
   } else if ms >= YELLOW_FROM_MS {
      YELLOW
   } else {
      GREY
   }
}

fn seconds(ms: u64) -> String {
   format!("{}.{}s", ms / 1000, ms % 1000 / 100)
}

fn clock(color: u32) -> Piece {
   Piece {
      text:    String::new(),
      color:   Some(color),
      symbols: vec![Symbol {
         art:   Art::Still(CLOCK_SVG.to_owned()),
         color: Some(color),
         link:  None,
      }],
   }
}

struct MessageLatency;

#[velacord_sdk::plugin(
   options: Options,
   description: "Shows a small clock and the delay next to messages that were slow to reach Discord",
   version: "0.3.2",
   author: "Velacord",
   enabled: false,
   tags: Hook,
)]
impl Plugin for MessageLatency {
   async fn start() -> Result<(), String> {
      let everywhere = Only::ALL;
      let decorators = vec![
         marks::add(Hook::Clock, Place::MessageHeader, 20)?,
         marks::add(Hook::Delay, Place::MessageHeader, 21)?,
      ];
      let subscription = events::listen(Hook::Arrived, Event::MessageCreate, everywhere)?;
      STATE.with_borrow_mut(|state| {
         state.decorators = decorators;
         state.subscription = Some(subscription);
      });
      apply(&Options::load());
      Ok(())
   }

   async fn heard(_tag: Hook, payload: &Heard) {
      if let Some((message, trip)) = payload.message().and_then(trip_of) {
         STATE.with_borrow_mut(|state| state.remember(message, trip));
      }
   }

   fn draw(tag: Hook, id: u64) -> Option<Drawing> {
      let ms = STATE.with_borrow(|state| state.slow_trip(id))?;
      let color = color_of(ms);
      let piece = match tag {
         Hook::Clock => clock(color),
         Hook::Delay => {
            Piece {
               text:    seconds(ms),
               color:   Some(color),
               symbols: Vec::new(),
            }
         },
         Hook::Arrived => return None,
      };
      Some(Drawing {
         pieces: vec![piece],
         wash:   None,
      })
   }

   async fn changed(_key: OptionsKey, options: Options) {
      apply(&options);
   }
}
