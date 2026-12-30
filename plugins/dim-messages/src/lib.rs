use std::collections::BTreeSet;

use velacord_sdk::{
   Hold,
   Tree,
   app,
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

const BODY: u32 = 1;
const CREATED: u32 = 2;
const GREY: u32 = 0x0080_848E;

impl Strength {
   const fn alpha(self) -> u32 {
      match self {
         Self::Light => 0x70,
         Self::Medium => 0xA8,
         Self::Strong => 0xD8,
      }
   }
}

velacord_sdk::options! {
   bots = switch(on),
      "Fade bots and webhooks",
      "Messages from bots, apps and webhooks show faded";

   people = people,
      "Fade these people",
      "Their messages show faded, without hiding or blocking them";

   words = lines,
      "Fade messages with these words",
      "One per line. Upper and lower case don't matter";

   strength = one_of Strength {
      Light "A little",
      *Medium "Clearly",
      Strong "A lot",
   },
      "How faded",
      "How far the text fades toward grey";
}

#[derive(Default)]
struct State {
   faded:  Notes<()>,
   bots:   bool,
   people: BTreeSet<u64>,
   words:  Vec<String>,
   tint:   u32,
}

velacord_sdk::memory! {
   STATE: State;
}

fn apply(options: &Options) {
   STATE.with_borrow_mut(|state| {
      state.bots = options.bots;
      state.people = options
         .people
         .split(|letter: char| letter == ',' || letter.is_whitespace())
         .filter_map(|part| part.trim().parse().ok())
         .collect();
      state.words = options
         .words
         .lines()
         .map(|word| word.trim().to_lowercase())
         .filter(|word| !word.is_empty())
         .collect();
      state.tint = (options.strength.alpha() << 24) | GREY;
      state.faded.start_over();
   });
}

fn active(state: &State) -> bool {
   state.bots || !state.people.is_empty() || !state.words.is_empty()
}

fn should_fade(message: &Tree) -> bool {
   let author = message.at("author");
   let id_of_author = author.as_ref().and_then(|author| author.id("id"));
   if id_of_author.is_some() && id_of_author == app::me() {
      return false;
   }
   let bot = author
      .as_ref()
      .and_then(|author| author.at("bot"))
      .and_then(|bot| bot.as_truth())
      .unwrap_or(false)
      || message.at("webhook_id").is_some_and(|hook| {
         hook.as_text().is_some_and(|text| !text.is_empty()) || hook.as_id().is_some()
      });
   STATE.with_borrow(|state| {
      if state.bots && bot {
         return true;
      }
      if id_of_author.is_some_and(|author| state.people.contains(&author)) {
         return true;
      }
      if state.words.is_empty() {
         return false;
      }
      let content = message.text("content").unwrap_or_default().to_lowercase();
      state
         .words
         .iter()
         .any(|word| content.contains(word.as_str()))
   })
}

fn note(id: u64, faded: bool) {
   STATE.with_borrow_mut(|state| state.faded.set(id, faded.then_some(())));
}

struct DimMessages;

#[velacord_sdk::plugin(
   options: Options,
   description: "Shows messages from bots, people you pick or with words you pick in a faded color, so the chat you care about stands out",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for DimMessages {
   async fn start() -> Result<(), String> {
      STATE.with_borrow_mut(|state| state.faded.draws_at(BODY, Place::MessageText, -5))?;
      let all = Only::ALL;
      events::listen(CREATED, Event::MessageCreate, all).offer("no new messages");
      apply(&Options::load());
      Ok(())
   }

   fn draw(_tag: u32, id: u64) -> Option<Drawing> {
      STATE.with_borrow_mut(|state| {
         let fades = active(state) && state.faded.of(id, BODY).is_some();
         fades.then(|| Drawing::wash(state.tint))
      })
   }

   async fn later(_tag: u32, id: u64) {
      let message = past::message(id).await;
      note(id, message.as_ref().is_some_and(should_fade));
   }

   async fn heard(_tag: u32, message: &Heard) {
      if let Some(id) = message.id("id") {
         note(id, should_fade(message));
      }
   }

   async fn changed(_key: OptionsKey, options: Options) {
      apply(&options);
   }
}
