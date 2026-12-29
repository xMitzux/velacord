use std::{
   cell::RefCell,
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
   marks::{
      self,
      Art,
      Drawing,
      Film,
      Marker,
      Piece,
      Place,
      Symbol,
   },
};

const ROW: u32 = 1;
const STARTED: u32 = 2;
const SENT: u32 = 3;
const FADED: u32 = 4;

const TYPING_LASTS_MS: u32 = 10_000;
const FRAME_MS: u32 = 110;
const DOT_COLOR: u32 = 0xFFB5_BAC1;
const DOTS_ACROSS: [u32; 3] = [5, 12, 19];
const HOPS: [u32; 10] = [0, 2, 4, 5, 4, 2, 0, 0, 0, 0];
const DOT_DELAY: usize = 2;

#[derive(Default)]
struct State {
   typists: HashMap<(u64, u64), u64>,
   notes:   u64,
   rows:    Option<Marker>,
   hooks:   Vec<Listener>,
}

impl State {
   fn busy(&self, channel: u64) -> bool {
      self.typists.keys().any(|(place, _)| *place == channel)
   }

   fn redraw(&self, channel: u64) {
      if let Some(rows) = &self.rows {
         rows.refresh(Some(channel));
      }
   }
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn someone_types(channel: u64, user: u64) {
   let note = STATE.with_borrow_mut(|state| {
      let was_busy = state.busy(channel);
      state.notes += 1;
      let note = state.notes;
      state.typists.insert((channel, user), note);
      if !was_busy {
         state.redraw(channel);
      }
      note
   });
   app::later(FADED, note);
}

fn stops_typing(channel: u64, user: u64) {
   STATE.with_borrow_mut(|state| {
      if state.typists.remove(&(channel, user)).is_some() && !state.busy(channel) {
         state.redraw(channel);
      }
   });
}

fn typist_of(note: u64) -> Option<(u64, u64)> {
   STATE.with_borrow(|state| {
      state
         .typists
         .iter()
         .find(|(_, latest)| **latest == note)
         .map(|(typist, _)| *typist)
   })
}

fn picture(step: usize) -> String {
   let dots = DOTS_ACROSS
      .iter()
      .enumerate()
      .map(|(dot, across)| {
         let hop = HOPS[(step + HOPS.len() - dot * DOT_DELAY) % HOPS.len()];
         format!(
            r##"<circle cx="{across}" cy="{}" r="2.5" fill="#fff"/>"##,
            15 - hop
         )
      })
      .collect::<String>();
   format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24">{dots}</svg>"#)
}

fn hopping_dots() -> Symbol {
   Symbol {
      art:   Art::Film(Film {
         frames:   (0..HOPS.len()).map(picture).collect(),
         frame_ms: FRAME_MS,
      }),
      color: Some(DOT_COLOR),
      link:  None,
   }
}

struct TypingIndicator;

#[velacord_sdk::plugin(
   platform: "desktop",
   description: "Puts three moving dots at the end of a channel in the channel list while somebody is typing there (desktop app)",
   version: "1.0.3",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for TypingIndicator {
   async fn start() -> Result<(), String> {
      let rows = marks::add(ROW, Place::ChannelEnd, 0)?;
      let everywhere = Only::ALL;
      let hooks = vec![
         events::listen(STARTED, Event::TypingStart, everywhere)?,
         events::listen(SENT, Event::MessageCreate, everywhere)?,
      ];
      STATE.with_borrow_mut(|state| {
         state.rows = Some(rows);
         state.hooks = hooks;
      });
      Ok(())
   }

   fn draw(_tag: u32, channel: u64) -> Option<Drawing> {
      if !STATE.with_borrow(|state| state.busy(channel)) {
         return None;
      }
      Some(Drawing {
         pieces: vec![Piece {
            text:    "…".to_owned(),
            color:   Some(DOT_COLOR),
            symbols: vec![hopping_dots()],
         }],
         wash:   None,
      })
   }

   async fn heard(tag: u32, payload: &Heard) {
      let Some(channel) = payload.channel() else {
         return;
      };
      if tag == SENT {
         if let Some(author) = payload.author() {
            stops_typing(channel, author);
         }
         return;
      }
      let typist = payload.id("user_id");
      if let Some(user) = typist
         && typist != app::me()
      {
         someone_types(channel, user);
      }
   }

   async fn later(_tag: u32, note: u64) {
      app::sleep(TYPING_LASTS_MS).await;
      if let Some((channel, user)) = typist_of(note) {
         stops_typing(channel, user);
      }
   }

   async fn account(_user: u64) {
      STATE.with_borrow_mut(|state| {
         state.typists.clear();
         if let Some(rows) = &state.rows {
            rows.refresh(None);
         }
      });
   }
}
