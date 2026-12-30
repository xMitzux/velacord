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
const UPDATED: u32 = 2;
const MUTED: u32 = 0xFF94_9BA4;

velacord_sdk::options! {
   skip_minutes = number(0.0),
      "Skip quick fixes",
      "Don't mark edits made within this many minutes of sending. 0 marks every edit";

   show_gap = switch(off),
      "Say how much later",
      "Adds how long after sending the edit happened, like 2 hours later";
}

#[derive(Default)]
struct State {
   edits:    Notes<u64>,
   skip_ms:  u64,
   show_gap: bool,
}

velacord_sdk::memory! {
   STATE: State;
}

fn apply(options: &Options) {
   STATE.with_borrow_mut(|state| {
      state.skip_ms = (options.skip_minutes.clamp(0.0, 1440.0) * 60_000.0) as u64;
      state.show_gap = options.show_gap;
      state.edits.redraw(None);
   });
}

fn edited_at(message: &Tree) -> Option<u64> {
   let text = message.text("edited_timestamp")?;
   clock::read(&text)
}

fn note(id: u64, edited: Option<u64>) {
   STATE.with_borrow_mut(|state| state.edits.set(id, edited));
}

fn label(id: u64, edited: u64, show_gap: bool) -> String {
   let sent = clock::made(id);
   let when = if clock::day(sent) == clock::day(edited) {
      clock::time(edited)
   } else {
      clock::long_stamp(edited)
   };
   if show_gap && edited > sent {
      format!("edited {when}, {} later", clock::words(edited - sent))
   } else {
      format!("edited {when}")
   }
}

struct EditedTime;

#[velacord_sdk::plugin(
   options: Options,
   description: "Shows when a message was edited, like edited 14:32, next to the author's name",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for EditedTime {
   async fn start() -> Result<(), String> {
      STATE.with_borrow_mut(|state| state.edits.draws_at(HEADER, Place::MessageHeader, 5))?;
      let all = Only::ALL;
      events::listen(UPDATED, Event::MessageUpdate, all).offer("no message updates");
      apply(&Options::load());
      Ok(())
   }

   fn draw(_tag: u32, id: u64) -> Option<Drawing> {
      STATE.with_borrow_mut(|state| {
         let edited = *state.edits.of(id, HEADER)?;
         let late = edited.saturating_sub(clock::made(id)) >= state.skip_ms;
         late.then(|| Drawing::words(label(id, edited, state.show_gap), MUTED))
      })
   }

   async fn later(_tag: u32, id: u64) {
      let message = past::message(id).await;
      note(id, message.as_ref().and_then(edited_at));
   }

   async fn heard(_tag: u32, message: &Heard) {
      if let (Some(id), Some(edited)) = (message.id("id"), edited_at(message)) {
         note(id, Some(edited));
      }
   }

   async fn changed(_key: OptionsKey, options: Options) {
      apply(&options);
   }
}
