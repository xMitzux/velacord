mod people;

use std::{
   collections::{
      HashSet,
      VecDeque,
   },
   mem,
   time::Duration,
};

use people::{
   People,
   nameless_in,
};
use velacord_sdk::{
   Hold,
   Message,
   Tree,
   app,
   events,
   events::{
      Event,
      Heard,
      Only,
   },
   rest,
   rest::{
      Endpoint,
      Method,
      Request,
      Route,
   },
   stay,
   tweaks,
   tweaks::Tweak,
};

const MOST_ASKED_PER_MESSAGE: usize = 3;
const MOST_QUEUED: usize = 50;
const WAITING_AT_MOST: usize = 200;
const PAUSE: Duration = Duration::from_millis(1500);
const SHORTEST_WAIT: f64 = 1.0;
const USUAL_WAIT: f64 = 30.0;
const LONGEST_WAIT: f64 = 600.0;
const TOO_MANY_REQUESTS: u16 = 429;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Arriving,
   Loading,
   Ask,
}

struct Waiting {
   id:      u64,
   message: Message,
   missing: Vec<u64>,
}

#[derive(Default)]
struct State {
   people:      People,
   unavailable: HashSet<u64>,
   queue:       VecDeque<u64>,
   waiting:     VecDeque<Waiting>,
   asking:      bool,
}

velacord_sdk::memory! {
   STATE: State;
}

enum Answer {
   Found(Tree),
   Unavailable,
   Later(Duration),
   Failed(String),
}

fn warn(text: &str) {
   app::warn(&format!("valid-user: {text}"));
}

impl State {
   fn queue_up(&mut self, person: u64) -> bool {
      if self.queue.contains(&person) {
         return true;
      }
      if self.queue.len() >= MOST_QUEUED {
         return false;
      }
      self.queue.push_back(person);
      true
   }

   fn ask_for(&mut self, message: &Message, mut missing: Vec<u64>) {
      let Some(id) = message.id("id") else {
         return;
      };
      missing.retain(|person| self.queue_up(*person));
      if missing.is_empty() {
         return;
      }
      match message.copy() {
         Some(copy) => {
            self.waiting.push_back(Waiting {
               id,
               message: copy,
               missing,
            });
         },
         None => warn("a message can't be updated later"),
      }
      if self.waiting.len() > WAITING_AT_MOST {
         self.waiting.pop_front();
      }
   }

   fn fill_in(&mut self, message: &Message) {
      self.people.learn_from(message);
      if let Some(id) = message.id("id") {
         self.waiting.retain(|waiting| waiting.id != id);
      }
      let mut nameless = nameless_in(message);
      let me = app::me();
      nameless.retain(|person| Some(*person) != me);
      if nameless.is_empty() {
         return;
      }
      if !self.people.add_names(message, &nameless) {
         warn("the names could not be added to a message");
      }
      nameless.retain(|person| !self.people.knows(*person));
      let is_from_a_bot = message
         .at("author")
         .is_none_or(|author| author.truth("bot").unwrap_or(false));
      if is_from_a_bot || nameless.len() > MOST_ASKED_PER_MESSAGE {
         return;
      }
      nameless.retain(|person| !self.unavailable.contains(person));
      self.ask_for(message, nameless);
   }

   fn finish(&mut self, person: u64) {
      self.queue.retain(|queued| *queued != person);
      let is_known = self.people.knows(person);
      for waiting in &mut self.waiting {
         if !waiting.missing.contains(&person) {
            continue;
         }
         waiting.missing.retain(|missing| *missing != person);
         if !is_known {
            continue;
         }
         if !self.people.add_names(&waiting.message, &[person]) {
            warn("a name could not be added to a message");
         } else if let Err(err) = events::feed(Event::MessageUpdate, &waiting.message.json(false)) {
            warn(&format!("a message was not updated: {}", err.name()));
         }
      }
      self.waiting.retain(|waiting| !waiting.missing.is_empty());
   }
}

fn fill_in(messages: &[Message]) {
   let starts = STATE.with_borrow_mut(|state| {
      messages.iter().for_each(|message| state.fill_in(message));
      !state.queue.is_empty() && !mem::replace(&mut state.asking, true)
   });
   if starts {
      app::later(Hook::Ask, 0);
   }
}

fn wait_time(body: &str) -> Duration {
   let seconds = Tree::parse(body)
      .and_then(|answer| answer.number("retry_after"))
      .unwrap_or(USUAL_WAIT);
   Duration::from_secs_f64(seconds.clamp(SHORTEST_WAIT, LONGEST_WAIT))
}

async fn pause(time: Duration) {
   app::sleep(u32::try_from(time.as_millis()).unwrap_or(u32::MAX)).await;
}

async fn profile_behind(person: u64) -> Answer {
   let path = format!("/users/{person}/profile?with_mutual_guilds=false&with_mutual_friends=false");
   let response = match rest::get(path).await {
      Ok(response) => response,
      Err(err) => return Answer::Failed(err.name().to_owned()),
   };
   match response.status {
      200..300 => {
         response
            .body
            .tree()
            .and_then(|profile| profile.at("user"))
            .map_or_else(
               || Answer::Failed("the answer has no user".to_owned()),
               Answer::Found,
            )
      },
      TOO_MANY_REQUESTS => Answer::Later(wait_time(&response.body.text())),
      400 | 403 | 404 => Answer::Unavailable,
      status => Answer::Failed(format!("status {status}")),
   }
}

fn next_person() -> Option<u64> {
   STATE.with_borrow_mut(|state| {
      let next = state.queue.front().copied();
      state.asking = next.is_some();
      next
   })
}

async fn ask_discord() {
   while let Some(person) = next_person() {
      if STATE.with_borrow(|state| state.people.knows(person)) {
         STATE.with_borrow_mut(|state| state.finish(person));
         continue;
      }
      match profile_behind(person).await {
         Answer::Found(profile) => {
            STATE.with_borrow_mut(|state| state.people.learn(&profile));
         },
         Answer::Unavailable => {
            STATE.with_borrow_mut(|state| state.unavailable.insert(person));
         },
         Answer::Later(time) => {
            pause(time).await;
            continue;
         },
         Answer::Failed(reason) => warn(&format!("a name could not be loaded: {reason}")),
      }
      STATE.with_borrow_mut(|state| state.finish(person));
      pause(PAUSE).await;
   }
}

struct ValidUser;

#[velacord_sdk::plugin(
   description: "Shows the real name of people who are mentioned but would appear as @unknown-user",
   warning: "Asks Discord for the profile of people who are mentioned but not loaded yet, and adds their names to the messages Discord keeps on this PC",
   version: "1.1.3",
   author: "Velacord",
   tags: Hook,
)]
impl Plugin for ValidUser {
   async fn start() -> Result<(), String> {
      let everywhere = Only::ALL;
      events::listen_first(Hook::Arriving, Event::MessageCreate, everywhere).hold()?;
      events::listen_first(Hook::Arriving, Event::MessageUpdate, everywhere).hold()?;
      stay(rest::hold_answers(
         Hook::Loading,
         &Route::to(Endpoint::Messages).only(Method::Get),
      ));
      tweaks::take(Tweak::OpenUnloadedUsers)
         .offer("names of people Discord hasn't loaded can't be clicked");
      Ok(())
   }

   async fn later(_tag: Hook, _id: u64) {
      ask_discord().await;
   }

   fn passes(_tag: Hook, payload: &Heard) -> bool {
      if let Some(message) = payload.message() {
         fill_in(std::slice::from_ref(message));
      }
      true
   }

   async fn held(_tag: Hook, _request: Request, status: u16, body: &Tree) -> Option<(u16, String)> {
      if (200..300).contains(&status) {
         fill_in(&body.messages());
      }
      None
   }
}
