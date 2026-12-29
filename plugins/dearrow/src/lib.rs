mod crowd;
mod links;

use std::{
   cell::RefCell,
   collections::{
      HashMap,
      HashSet,
      VecDeque,
   },
};

use velacord_sdk::{
   Message,
   Tree,
   Trouble,
   app,
   events::{
      self,
      Event,
      Heard,
      Listener,
      Only,
   },
   rest::{
      self,
      Endpoint,
      Method,
      Request,
      Route,
   },
};

use crate::crowd::Rewording;

const NEW_MESSAGE: u32 = 1;
const HISTORY: u32 = 2;
const ASK: u32 = 3;
const HAND_OVER: u32 = 4;

const MOST_REMEMBERED: usize = 2_000;
const MOST_HELPERS: u32 = 3;
const PAUSE_MS: u64 = 60_000;
const HISTORY_SETTLES_MS: u32 = 800;

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "titles",
      title = "Replace titles",
      about = "Show the title people on DeArrow wrote for the video",
      usual = true
   )]
   titles:     bool,
   #[option(
      key = "thumbnails",
      title = "Replace thumbnails",
      about = "Show the frame people on DeArrow picked for the video",
      usual = true
   )]
   thumbnails: bool,
}

struct Parcel {
   message:      Message,
   missing:      HashSet<String>,
   from_history: bool,
}

#[derive(Default)]
struct State {
   rewordings:  HashMap<String, Rewording>,
   oldest:      VecDeque<String>,
   parcels:     HashMap<u64, Parcel>,
   asked:       HashSet<String>,
   questions:   VecDeque<String>,
   helpers:     u32,
   quiet_until: u64,
   hooks:       Vec<Listener>,
   history:     Option<rest::Watch>,
}

impl State {
   fn remember(&mut self, video: String, rewording: Rewording) {
      if self.rewordings.insert(video.clone(), rewording).is_none() {
         self.oldest.push_back(video);
      }
      if self.oldest.len() > MOST_REMEMBERED
         && let Some(video) = self.oldest.pop_front()
      {
         self.rewordings.remove(&video);
      }
   }

   fn question(&mut self, video: &str) {
      if !self.asked.insert(video.to_owned()) {
         return;
      }
      self.questions.push_back(video.to_owned());
      if self.helpers < MOST_HELPERS {
         self.helpers += 1;
         app::later(ASK, 0);
      }
   }

   fn answered(&mut self, video: &str) {
      self.asked.remove(video);
      for (id, parcel) in &mut self.parcels {
         if parcel.missing.remove(video) && parcel.missing.is_empty() {
            app::later(HAND_OVER, *id);
         }
      }
   }
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

#[derive(Default)]
struct Outcome {
   changed: bool,
   missing: HashSet<String>,
}

fn reword(embed: &Tree, rewording: &Rewording, options: &Options) -> Result<bool, Trouble> {
   let mut changed = false;
   if options.titles
      && let Some(title) = &rewording.title
      && embed.text("title").is_some_and(|before| before != *title)
   {
      embed.put_text("title", title)?;
      changed = true;
   }
   let before = embed
      .at("thumbnail")
      .and_then(|picture| picture.text("url"));
   if options.thumbnails
      && let Some(picture) = &rewording.picture
      && before.is_some_and(|before| before != *picture)
   {
      embed.put_text("thumbnail/url", picture)?;
      changed = true;
   }
   Ok(changed)
}

fn reword_all(message: &Message, options: &Options) -> Outcome {
   let mut outcome = Outcome::default();
   let mut embeds = message.list("embeds");
   for forwarded in message.list("message_snapshots/*/message") {
      embeds.extend(forwarded.list("embeds"));
   }
   for embed in embeds {
      let Some(video) = embed.text("url").and_then(|link| links::video_id(&link)) else {
         continue;
      };
      let known = STATE.with_borrow(|state| state.rewordings.get(&video).cloned());
      let Some(rewording) = known else {
         outcome.missing.insert(video);
         continue;
      };
      match reword(&embed, &rewording, options) {
         Ok(changed) => outcome.changed |= changed,
         Err(err) => app::warn(&format!("a preview can't be changed: {}", err.name())),
      }
   }
   outcome
}

fn look_at(message: &Message, from_history: bool) {
   let options = Options::load();
   if !options.titles && !options.thumbnails {
      return;
   }
   let missing = reword_all(message, &options).missing;
   let Some(id) = message.id("id").filter(|_| !missing.is_empty()) else {
      return;
   };
   if STATE.with_borrow(|state| app::clock() < state.quiet_until) {
      return;
   }
   let Some(copy) = message.copy() else {
      app::warn("a message can't be changed later");
      return;
   };
   STATE.with_borrow_mut(|state| {
      for video in &missing {
         state.question(video);
      }
      state.parcels.insert(id, Parcel {
         message: copy,
         missing,
         from_history,
      });
   });
}

fn next_question() -> Option<String> {
   STATE.with_borrow_mut(|state| {
      let question = state.questions.pop_front();
      if question.is_none() {
         state.helpers -= 1;
      }
      question
   })
}

async fn ask_the_crowd() {
   while let Some(video) = next_question() {
      let quiet = STATE.with_borrow(|state| app::clock() < state.quiet_until);
      let answer = if quiet {
         None
      } else {
         Some(crowd::rewording_of(&video, Options::load().thumbnails).await)
      };
      STATE.with_borrow_mut(|state| {
         match answer {
            Some(Ok(rewording)) => state.remember(video.clone(), rewording),
            Some(Err(err)) => {
               state.quiet_until = app::clock() + PAUSE_MS;
               app::warn(&format!("no new titles for a minute: {err}"));
            },
            None => {},
         }
         state.answered(&video);
      });
   }
}

async fn hand_over(id: u64) {
   let from_history = STATE.with_borrow(|state| {
      state
         .parcels
         .get(&id)
         .is_some_and(|parcel| parcel.from_history)
   });
   if from_history {
      app::sleep(HISTORY_SETTLES_MS).await;
   }
   let parcel = STATE.with_borrow_mut(|state| {
      let complete = state.parcels.get(&id)?.missing.is_empty();
      if complete {
         state.parcels.remove(&id)
      } else {
         None
      }
   });
   let Some(Parcel { message, .. }) = parcel else {
      return;
   };
   if !reword_all(&message, &Options::load()).changed {
      return;
   }
   if let Err(err) = events::feed(Event::MessageUpdate, &message.json(false)) {
      app::warn(&format!("a new title can't be shown: {}", err.name()));
   }
}

struct DeArrow;

#[velacord_sdk::plugin(
   options: Options,
   description: "Shows honest titles and pictures from the DeArrow community in YouTube previews",
   warning: "Sends the video ID of YouTube links in all messages you receive or open to DeArrow (sponsor.ajay.app). New thumbnails come from dearrow-thumb.ajay.app",
   version: "0.3.3",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for DeArrow {
   async fn start() -> Result<(), String> {
      let everywhere = Only::ALL;
      let hooks = vec![
         events::listen_first(NEW_MESSAGE, Event::MessageCreate, everywhere)?,
         events::listen_first(NEW_MESSAGE, Event::MessageUpdate, everywhere)?,
      ];
      let history = rest::hold_answers(HISTORY, &Route::to(Endpoint::Messages).only(Method::Get));
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.history = Some(history);
      });
      Ok(())
   }

   fn passes(_tag: u32, payload: &Heard) -> bool {
      if let Some(message) = payload.message() {
         look_at(&message, false);
      }
      true
   }

   async fn held(_tag: u32, _request: Request, status: u16, body: &Tree) -> Option<(u16, String)> {
      if status == 200 {
         for message in body.messages() {
            look_at(&message, true);
         }
      }
      None
   }

   async fn later(tag: u32, id: u64) {
      match tag {
         ASK => ask_the_crowd().await,
         HAND_OVER => hand_over(id).await,
         _ => {},
      }
   }

   async fn changed(_key: OptionsKey, _options: Options) {
      STATE.with_borrow_mut(|state| {
         state.rewordings.clear();
         state.oldest.clear();
      });
   }
}
