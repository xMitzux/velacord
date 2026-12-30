use velacord_sdk::{
   Hold,
   Message,
   events,
   events::{
      Event,
      Heard,
      Only,
   },
   marks::{
      Drawing,
      Notes,
      Piece,
      Place,
      Symbol,
   },
};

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

velacord_sdk::options! {
   threshold = number(2.0),
      "Threshold",
      "How many seconds a message has to take before it gets a clock";

   show_bots = switch(off),
      "Mark bots",
      "Bots get a clock too, if their message says when it was sent";
}

#[derive(Clone, Copy, PartialEq)]
struct Trip {
   ms:  u64,
   bot: bool,
}

#[derive(Default)]
struct State {
   trips:        Notes<Trip>,
   threshold_ms: u64,
   show_bots:    bool,
}

fn slow_trip(message: u64) -> Option<u64> {
   STATE.with_borrow(|state| {
      let trip = state.trips.known(message)?;
      let shown = trip.ms >= state.threshold_ms && (state.show_bots || !trip.bot);
      shown.then_some(trip.ms)
   })
}

velacord_sdk::memory! {
   STATE: State;
}

fn apply(options: &Options) {
   STATE.with_borrow_mut(|state| {
      state.threshold_ms = (options.threshold.max(0.0) * 1000.0) as u64;
      state.show_bots = options.show_bots;
      state.trips.redraw(None);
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
   Piece::icons([Symbol::svg(CLOCK_SVG, color)]).tinted(color)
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
      STATE.with_borrow_mut(|state| {
         state
            .trips
            .draws_at(Hook::Clock, Place::MessageHeader, 20)?;
         state.trips.draws_at(Hook::Delay, Place::MessageHeader, 21)
      })?;
      events::listen(Hook::Arrived, Event::MessageCreate, everywhere).hold()?;
      apply(&Options::load());
      Ok(())
   }

   async fn heard(_tag: Hook, payload: &Heard) {
      if let Some((message, trip)) = payload.message().and_then(trip_of) {
         STATE.with_borrow_mut(|state| state.trips.set(message, Some(trip)));
      }
   }

   fn draw(tag: Hook, id: u64) -> Option<Drawing> {
      let ms = slow_trip(id)?;
      let color = color_of(ms);
      let piece = match tag {
         Hook::Clock => clock(color),
         Hook::Delay => Piece::words(seconds(ms)).tinted(color),
         Hook::Arrived => return None,
      };
      Some(Drawing::row([piece]))
   }

   async fn changed(_key: OptionsKey, options: Options) {
      apply(&options);
   }
}
