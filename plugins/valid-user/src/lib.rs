mod people;

use std::{
   cell::RefCell,
   collections::{
      HashSet,
      VecDeque,
   },
   time::Duration,
};

use exports::velacord::plugin::rewrite_handler::Verdict;
use people::{
   People,
   nameless_in,
};
use velacord::plugin::{
   discord::{
      Interceptor,
      Method,
      Request,
      Response,
      Route,
      get,
   },
   discord_write::intercept_responses,
   entities::{
      Body,
      Message,
   },
   gateway::{
      Filter,
      Payload,
      Subscription,
   },
   host::{
      current_user,
      defer,
      sleep,
   },
   json::Value,
   log::{
      Level,
      write,
   },
   rewrite::{
      enqueue_update,
      intercept,
   },
   tweaks::{
      Held,
      take,
   },
};
use velacord_sdk::{
   Api,
   Event,
   Tweak,
};

const MOST_ASKED_PER_MESSAGE: usize = 3;
const MOST_QUEUED: usize = 50;
const MOST_WAITING: usize = 200;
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
   people:        People,
   unavailable:   HashSet<u64>,
   queue:         VecDeque<u64>,
   waiting:       VecDeque<Waiting>,
   asking:        bool,
   subscriptions: Vec<Subscription>,
   interceptor:   Option<Interceptor>,
   open_profiles: Option<Held>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

enum Answer {
   Found(Value),
   Unavailable,
   Later(Duration),
   Failed(String),
}

fn warn(text: &str) {
   write(Level::Warn, &format!("valid-user: {text}"));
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
      let Some(id) = message.id() else {
         return;
      };
      missing.retain(|person| self.queue_up(*person));
      if missing.is_empty() {
         return;
      }
      match message.detach() {
         Ok(copy) => {
            self.waiting.push_back(Waiting {
               id,
               message: copy,
               missing,
            });
         },
         Err(err) => warn(&format!("a message can't be updated later: {}", err.name())),
      }
      if self.waiting.len() > MOST_WAITING {
         self.waiting.pop_front();
      }
   }

   fn fill_in(&mut self, message: &Message) {
      self.people.learn_from(message);
      if let Some(id) = message.id() {
         self.waiting.retain(|waiting| waiting.id != id);
      }
      let mut nameless = nameless_in(message);
      let me = current_user();
      nameless.retain(|person| Some(*person) != me);
      if nameless.is_empty() {
         return;
      }
      if !self.people.add_names(message, &nameless) {
         warn("the names could not be added to a message");
      }
      nameless.retain(|person| !self.people.knows(*person));
      let is_from_a_bot = message.author().is_none_or(|author| author.bot());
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
         } else if let Err(err) = enqueue_update(&waiting.message) {
            warn(&format!("a message was not updated: {}", err.name()));
         }
      }
      self.waiting.retain(|waiting| !waiting.missing.is_empty());
   }
}

fn fill_in(messages: &[Message]) {
   let must_ask = STATE.with_borrow_mut(|state| {
      for message in messages {
         state.fill_in(message);
      }
      let must_ask = !state.asking && !state.queue.is_empty();
      state.asking |= must_ask;
      must_ask
   });
   if must_ask {
      defer(Hook::Ask.into(), 0);
   }
}

fn wait_time(body: &str) -> Duration {
   let seconds = Value::parse(body)
      .and_then(|answer| answer.get("retry_after")?.number())
      .unwrap_or(USUAL_WAIT);
   Duration::from_secs_f64(seconds.clamp(SHORTEST_WAIT, LONGEST_WAIT))
}

async fn pause(time: Duration) {
   sleep(u32::try_from(time.as_millis()).unwrap_or(u32::MAX)).await;
}

async fn profile_of(person: u64) -> Answer {
   let path = format!("/users/{person}/profile?with_mutual_guilds=false&with_mutual_friends=false");
   let response = match get(path).await {
      Ok(response) => response,
      Err(err) => return Answer::Failed(err.name().to_owned()),
   };
   match response.status {
      200..300 => {
         Value::parse(&response.body)
            .and_then(|profile| profile.get("user"))
            .map_or_else(|| Answer::Failed("the answer has no user".to_owned()), Answer::Found)
      },
      TOO_MANY_REQUESTS => Answer::Later(wait_time(&response.body)),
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
      match profile_of(person).await {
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
   grants: [rewrite, discord_write],
   description: "Shows the real name of people who are mentioned but would appear as @unknown-user",
   warning: "Asks Discord for the profile of people who are mentioned but not loaded yet, and adds their names to the messages Discord keeps on this PC",
   version: "1.1.2",
   author: "Velacord",
   tags: Hook,
)]
impl Plugin for ValidUser {
   async fn init() -> Result<(), String> {
      let everywhere = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let subscriptions = vec![
         intercept(Hook::Arriving.into(), Event::MessageCreate.name(), everywhere)?,
         intercept(Hook::Arriving.into(), Event::MessageUpdate.name(), everywhere)?,
      ];
      let interceptor = intercept_responses(Hook::Loading.into(), &Route {
         method:   Some(Method::Get),
         endpoint: Api::Messages.into(),
      });
      let open_profiles = take(Tweak::OpenUnloadedUsers.name())
         .inspect_err(|err| {
            write(
               Level::Info,
               &format!("valid-user: names of people Discord hasn't loaded can't be clicked: {}", err.name()),
            );
         })
         .ok();
      STATE.with_borrow_mut(|state| {
         state.subscriptions = subscriptions;
         state.interceptor = Some(interceptor);
         state.open_profiles = open_profiles;
      });
      Ok(())
   }

   async fn deferred(_tag: Hook, _id: u64) {
      ask_discord().await;
   }

   fn rewrite(_tag: Hook, payload: &Payload) -> Verdict {
      if let Some(message) = payload.message() {
         fill_in(&[message]);
      }
      Verdict::Keep
   }

   async fn discord_rewrite_response(_tag: Hook, _request: Request, status: u16, body: &Body) -> Option<Response> {
      if (200..300).contains(&status) {
         fill_in(&body.messages());
      }
      None
   }
}
