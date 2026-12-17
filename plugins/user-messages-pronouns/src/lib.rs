use std::{
   cell::{
      Cell,
      RefCell,
   },
   collections::{
      HashMap,
      HashSet,
      VecDeque,
   },
};

use velacord::plugin::{
   discord::{
      Interceptor,
      Method,
      Request,
      RequestError,
      Route,
      get,
      observe,
   },
   entities::Body,
   host::{
      current_user,
      defer,
      now,
      sleep,
   },
   json::Value,
   ui::{
      Decorator,
      Piece,
      Rendered,
      decorate,
      toast,
   },
};
use velacord_sdk::{
   Api,
   Decoration,
};

const FRESH_MS: u64 = 24 * 60 * 60_000;
const PAUSE_MS: u32 = 5_000;
const HOUR_MS: u64 = 60 * 60_000;
const PER_HOUR: usize = 40;
const QUEUE_LIMIT: usize = 20;
const REMEMBERED: usize = 5_000;
const MUTED: u32 = 0xFF94_9BA4;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Header,
   Profiles,
   Worker,
}

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "lookUp",
      title = "Look up pronouns",
      description = "Load the profile of people in chat to find their pronouns. When off, only profiles you open are used.",
      default = true
   )]
   look_up:  bool,
   #[setting(
      key = "showOwn",
      title = "Show my own pronouns",
      description = "Also show pronouns next to your own name",
      default = true
   )]
   show_own: bool,
}

thread_local! {
   static HEADER: RefCell<Option<Decorator>> = const { RefCell::new(None) };
   static WATCH: RefCell<Option<Interceptor>> = const { RefCell::new(None) };
   static KNOWN: RefCell<HashMap<u64, (String, u64)>> = RefCell::new(HashMap::new());
   static QUEUED: RefCell<VecDeque<u64>> = const { RefCell::new(VecDeque::new()) };
   static WAITING: RefCell<HashSet<u64>> = RefCell::new(HashSet::new());
   static ASKED: RefCell<VecDeque<u64>> = const { RefCell::new(VecDeque::new()) };
   static WORKING: Cell<bool> = const { Cell::new(false) };
}

fn learn(user: u64, pronouns: &str) {
   KNOWN.with_borrow_mut(|known| {
      if known.len() >= REMEMBERED {
         known.clear();
      }
      known.insert(user, (pronouns.trim().to_owned(), now()));
   });
   HEADER.with_borrow(|header| {
      if let Some(header) = header {
         header.invalidate(Some(user));
      }
   });
}

fn pronouns_in(profile: &Value) -> Option<(u64, String)> {
   let user = profile.get("user")?.get("id")?.unsigned()?;
   let from_member = profile
      .get("guild_member_profile")
      .and_then(|member| member.get("pronouns"))
      .and_then(|pronouns| pronouns.text())
      .filter(|pronouns| !pronouns.trim().is_empty());
   let from_user = profile
      .get("user_profile")
      .and_then(|user| user.get("pronouns"))
      .and_then(|pronouns| pronouns.text());
   Some((user, from_member.or(from_user).unwrap_or_default()))
}

fn queue(user: u64) {
   let added = WAITING.with_borrow_mut(|waiting| waiting.insert(user));
   if !added {
      return;
   }
   QUEUED.with_borrow_mut(|queued| {
      if queued.len() >= QUEUE_LIMIT
         && let Some(dropped) = queued.pop_front()
      {
         WAITING.with_borrow_mut(|waiting| waiting.remove(&dropped));
      }
      queued.push_back(user);
   });
   if !WORKING.replace(true) {
      defer(Hook::Worker.into(), 0);
   }
}

fn until_next() -> u64 {
   let at = now();
   ASKED.with_borrow_mut(|asked| {
      while asked.front().is_some_and(|first| at.saturating_sub(*first) >= HOUR_MS) {
         asked.pop_front();
      }
      match asked.front() {
         Some(first) if asked.len() >= PER_HOUR => HOUR_MS - at.saturating_sub(*first),
         _ => {
            asked.push_back(at);
            0
         },
      }
   })
}

async fn look_up(user: u64) -> Option<u32> {
   match get(format!("/users/{user}/profile")).await {
      Ok(response) if response.status == 200 => {
         if let Some((id, pronouns)) = Value::parse(&response.body).and_then(|p| pronouns_in(&p)) {
            learn(id, &pronouns);
         }
         None
      },
      Ok(response) if response.status == 429 => {
         let wait = Value::parse(&response.body)
            .and_then(|limit| limit.get("retry_after"))
            .and_then(|after| after.number())
            .unwrap_or(5.0);
         #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "clamped")]
         Some((wait.clamp(1.0, 120.0) * 1000.0) as u32)
      },
      Ok(_) => {
         learn(user, "");
         None
      },
      Err(RequestError::NoSessionYet) => Some(10_000),
      Err(_) => {
         learn(user, "");
         None
      },
   }
}

async fn work() {
   loop {
      if QUEUED.with_borrow(VecDeque::is_empty) {
         WORKING.set(false);
         return;
      }
      if !Options::load().look_up {
         QUEUED.with_borrow_mut(VecDeque::clear);
         WAITING.with_borrow_mut(HashSet::clear);
         WORKING.set(false);
         return;
      }
      let wait = until_next();
      if wait > 0 {
         sleep(wait.min(60_000) as u32).await;
         continue;
      }
      let Some(user) = QUEUED.with_borrow_mut(VecDeque::pop_back) else {
         continue;
      };
      let fresh = KNOWN.with_borrow(|known| known.get(&user).is_some_and(|(_, at)| now().saturating_sub(*at) <= FRESH_MS));
      if fresh {
         WAITING.with_borrow_mut(|waiting| waiting.remove(&user));
         ASKED.with_borrow_mut(VecDeque::pop_back);
         continue;
      }
      let retry = look_up(user).await;
      if let Some(wait) = retry {
         QUEUED.with_borrow_mut(|queued| queued.push_back(user));
         sleep(wait).await;
      } else {
         WAITING.with_borrow_mut(|waiting| waiting.remove(&user));
         sleep(PAUSE_MS).await;
      }
   }
}

struct UserMessagesPronouns;

#[velacord_sdk::plugin(
   settings: Options,
   tags: Hook,
   grants: [discord_read],
   description: "Shows people's pronouns next to their name in chat, not only on their profile",
   warning: "Asks Discord for the profile of people whose messages you see, at most 40 an hour, to read their pronouns. Turn off Look up pronouns to stop this",
   version: "1.0.4",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for UserMessagesPronouns {
   async fn init() -> Result<(), String> {
      let header = decorate(Hook::Header.into(), Decoration::AuthorName.name(), 0)
         .map_err(|err| err.name().to_owned())?;
      HEADER.set(Some(header));
      WATCH.set(Some(observe(Hook::Profiles.into(), &Route {
         method:   Some(Method::Get),
         endpoint: Api::Profile.into(),
      })));
      Ok(())
   }

   fn render(tag: Hook, id: u64) -> Option<Rendered> {
      if tag != Hook::Header {
         return None;
      }
      let options = Options::load();
      if !options.show_own && current_user() == Some(id) {
         return None;
      }
      let known = KNOWN.with_borrow(|known| known.get(&id).cloned());
      let stale = known
         .as_ref()
         .is_none_or(|(_, at)| now().saturating_sub(*at) > FRESH_MS);
      if stale && options.look_up {
         queue(id);
      }
      let (pronouns, _) = known?;
      if pronouns.is_empty() {
         return None;
      }
      Some(Rendered {
         pieces: vec![Piece {
            text:  pronouns,
            color: Some(MUTED),
            icons: Vec::new(),
         }],
         tint:   None,
      })
   }

   async fn deferred(tag: Hook, _id: u64) {
      if tag == Hook::Worker {
         work().await;
      }
   }

   async fn discord_response(_tag: Hook, _request: Request, status: u16, body: &Body) {
      if status != 200 {
         return;
      }
      if let Some((user, pronouns)) = body.json().and_then(|profile| pronouns_in(&profile)) {
         learn(user, &pronouns);
      }
   }

   async fn setting_changed(_key: OptionsKey, _options: Options) {
      HEADER.with_borrow(|header| {
         if let Some(header) = header {
            header.invalidate(None);
         }
      });
      toast("Saved");
   }
}
