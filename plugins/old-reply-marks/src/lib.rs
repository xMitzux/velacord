use velacord_sdk::{
   Hold,
   Tree,
   clock,
   events,
   events::{
      Event,
      Heard,
      Only,
   },
   marks::{
      Drawing,
      Notes,
      Place,
   },
   past,
};

const HEADER: u32 = 1;
const CREATED: u32 = 2;
const REPLY: u64 = 19;
const HOUR_MS: u64 = 3_600_000;
const AMBER: u32 = 0xFFF0_B232;

velacord_sdk::options! {
   hours = number(24.0),
      "Mark replies to messages older than",
      "In hours. 24 marks replies to anything from before yesterday";
}

#[derive(Default)]
struct State {
   gaps:     Notes<u64>,
   least_ms: u64,
}

velacord_sdk::memory! {
   STATE: State;
}

fn apply(options: &Options) {
   STATE.with_borrow_mut(|state| {
      state.least_ms = (options.hours.clamp(1.0, 24.0 * 365.0) * HOUR_MS as f64) as u64;
      state.gaps.redraw(None);
   });
}

fn gap_of(message: &Tree) -> Option<u64> {
   if message.id("type")? != REPLY {
      return None;
   }
   let [answer, original] = ["id", "message_reference/message_id"].map(|path| message.id(path));
   clock::made(answer?).checked_sub(clock::made(original?))
}

fn note(id: u64, gap: Option<u64>) {
   STATE.with_borrow_mut(|state| state.gaps.set(id, gap));
}

struct OldReplyMarks;

#[velacord_sdk::plugin(
   options: Options,
   description: "Marks replies to old messages with how much earlier the original was sent, so you know an answer isn't about today",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for OldReplyMarks {
   async fn start() -> Result<(), String> {
      STATE.with_borrow_mut(|state| state.gaps.draws_at(HEADER, Place::MessageHeader, 2))?;
      let all = Only::ALL;
      events::listen(CREATED, Event::MessageCreate, all).offer("no new messages");
      apply(&Options::load());
      Ok(())
   }

   fn draw(_tag: u32, id: u64) -> Option<Drawing> {
      let gap = STATE.with_borrow_mut(|state| {
         let least = state.least_ms;
         state
            .gaps
            .of(id, HEADER)
            .copied()
            .filter(|gap| *gap >= least)
      })?;
      let text = format!("reply to a message sent {} earlier", clock::words(gap));
      Some(Drawing::words(text, AMBER))
   }

   async fn later(_tag: u32, id: u64) {
      let message = past::message(id).await;
      note(id, message.as_ref().and_then(gap_of));
   }

   async fn heard(_tag: u32, message: &Heard) {
      if let Some(id) = message.id("id") {
         note(id, gap_of(message));
      }
   }

   async fn changed(_key: OptionsKey, options: Options) {
      apply(&options);
   }
}
