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

use velacord_sdk::{
   Tree,
   Trouble,
   app,
   marks::{
      self,
      Drawing,
      Marker,
      Piece,
   },
   rest::{
      self,
      Endpoint,
      Method,
      Request,
      Route,
   },
   screen,
};

const FRESH_MS: u64 = 24 * 60 * 60_000;
const RETRY_MS: u64 = 60 * 60_000;
const PAUSE_MS: u32 = 1_000;
const HOUR_MS: u64 = 60 * 60_000;
const PER_HOUR: usize = 40;
const QUEUE_LIMIT: usize = 20;
const REMEMBERED: usize = 5_000;
const MUTED: u32 = 0xFF94_9BA4;
const NO_SERVER: u64 = 0;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Header,
   Profiles,
   Worker,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Offers)]
enum Format {
   #[offer(value = "lowercase", label = "Lowercase")]
   Lowercase,
   #[offer(value = "asWritten", label = "As written")]
   AsWritten,
}

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "lookUp",
      title = "Look up pronouns",
      about = "Load the profile of people in chat to find their pronouns. When off, only profiles you open are used.",
      usual = true
   )]
   look_up:  bool,
   #[option(
      key = "showOwn",
      title = "Show my own pronouns",
      about = "Also show pronouns next to your own name",
      usual = true
   )]
   show_own: bool,
   #[option(
      key = "format",
      title = "Pronoun format",
      about = "Show pronouns in lowercase or the way the person wrote them",
      usual = Format::Lowercase
   )]
   format:   Format,
}

type Place = (u64, u64);

struct Known {
   pronouns: String,
   until:    u64,
}

thread_local! {
   static HEADER: RefCell<Option<Marker>> = const { RefCell::new(None) };
   static WATCH: RefCell<Option<rest::Watch>> = const { RefCell::new(None) };
   static KNOWN: RefCell<HashMap<Place, Known>> = RefCell::new(HashMap::new());
   static BOTS: RefCell<HashSet<u64>> = RefCell::new(HashSet::new());
   static QUEUED: RefCell<VecDeque<Place>> = const { RefCell::new(VecDeque::new()) };
   static WAITING: RefCell<HashSet<Place>> = RefCell::new(HashSet::new());
   static ASKED: RefCell<VecDeque<u64>> = const { RefCell::new(VecDeque::new()) };
   static WORKING: Cell<bool> = const { Cell::new(false) };
}

fn remember(place: Place, pronouns: &str, keep_for: u64) {
   KNOWN.with_borrow_mut(|known| {
      if known.len() >= REMEMBERED {
         known.clear();
      }
      known.insert(place, Known {
         pronouns: pronouns.trim().to_owned(),
         until:    app::clock().saturating_add(keep_for),
      });
   });
}

fn redraw(user: u64) {
   HEADER.with_borrow(|header| {
      if let Some(header) = header {
         header.refresh(Some(user));
      }
   });
}

fn text_at(profile: &Tree, section: &str) -> Option<String> {
   profile
      .field(section)?
      .at("pronouns")?
      .as_text()
      .map(|pronouns| pronouns.trim().to_owned())
      .filter(|pronouns| !pronouns.is_empty())
}

fn learn_profile(guild: u64, profile: &Tree) -> Option<u64> {
   let account = profile.at("user")?;
   let user = account.id("id")?;
   if account.truth("bot") == Some(true) {
      BOTS.with_borrow_mut(|bots| bots.insert(user));
      return Some(user);
   }
   let own = text_at(profile, "user_profile").unwrap_or_default();
   remember((NO_SERVER, user), &own, FRESH_MS);
   if guild != NO_SERVER {
      let in_server = text_at(profile, "guild_member_profile").unwrap_or(own);
      remember((guild, user), &in_server, FRESH_MS);
   }
   Some(user)
}

fn shown(place: Place) -> Option<String> {
   let at = app::clock();
   KNOWN.with_borrow(|known| {
      let fresh = |key: &Place| known.get(key).filter(|entry| entry.until > at);
      fresh(&place)
         .or_else(|| fresh(&(NO_SERVER, place.1)))
         .map(|entry| entry.pronouns.clone())
   })
}

fn needs_look_up(place: Place) -> bool {
   let at = app::clock();
   KNOWN.with_borrow(|known| known.get(&place).is_none_or(|entry| entry.until <= at))
}

fn queue(place: Place) {
   let added = WAITING.with_borrow_mut(|waiting| waiting.insert(place));
   if !added {
      return;
   }
   QUEUED.with_borrow_mut(|queued| {
      if queued.len() >= QUEUE_LIMIT
         && let Some(dropped) = queued.pop_front()
      {
         WAITING.with_borrow_mut(|waiting| waiting.remove(&dropped));
      }
      queued.push_back(place);
   });
   if !WORKING.replace(true) {
      app::later(Hook::Worker, 0);
   }
}

fn until_next() -> u64 {
   let at = app::clock();
   ASKED.with_borrow_mut(|asked| {
      while asked
         .front()
         .is_some_and(|first| at.saturating_sub(*first) >= HOUR_MS)
      {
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

fn profile_path((guild, user): Place) -> String {
   if guild == NO_SERVER {
      format!("/users/{user}/profile")
   } else {
      format!("/users/{user}/profile?guild_id={guild}")
   }
}

async fn look_up(place: Place) -> Option<u32> {
   match rest::get(profile_path(place)).await {
      Ok(response) if response.status == 200 => {
         let learned = response
            .body
            .tree()
            .and_then(|profile| learn_profile(place.0, &profile));
         if learned.is_none() {
            remember(place, "", RETRY_MS);
         }
         redraw(place.1);
         None
      },
      Ok(response) if response.status == 429 => {
         let wait = response
            .body
            .tree()
            .and_then(|limit| limit.at("retry_after"))
            .and_then(|after| after.as_number())
            .unwrap_or(5.0);
         #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "clamped"
         )]
         Some((wait.clamp(1.0, 120.0) * 1000.0) as u32)
      },
      Err(Trouble::NotReady) => Some(10_000),
      Ok(_) | Err(_) => {
         remember(place, "", RETRY_MS);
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
         app::sleep(wait.min(60_000) as u32).await;
         continue;
      }
      let Some(place) = QUEUED.with_borrow_mut(VecDeque::pop_back) else {
         continue;
      };
      let bot = BOTS.with_borrow(|bots| bots.contains(&place.1));
      if bot || !needs_look_up(place) {
         WAITING.with_borrow_mut(|waiting| waiting.remove(&place));
         ASKED.with_borrow_mut(VecDeque::pop_back);
         continue;
      }
      let retry = look_up(place).await;
      if let Some(wait) = retry {
         QUEUED.with_borrow_mut(|queued| queued.push_back(place));
         app::sleep(wait).await;
      } else {
         WAITING.with_borrow_mut(|waiting| waiting.remove(&place));
         app::sleep(PAUSE_MS).await;
      }
   }
}

fn server_of(request: &Request) -> u64 {
   request
      .query
      .iter()
      .find(|(key, _)| key == "guild_id")
      .and_then(|(_, value)| value.parse().ok())
      .or(request.guild)
      .unwrap_or(NO_SERVER)
}

fn formatted(pronouns: &str, format: Format) -> String {
   let single_line = pronouns.split_whitespace().collect::<Vec<_>>().join(" ");
   match format {
      Format::Lowercase => single_line.to_lowercase(),
      Format::AsWritten => single_line,
   }
}

struct UserMessagesPronouns;

#[velacord_sdk::plugin(
   options: Options,
   tags: Hook,
   description: "Shows people's pronouns next to their name in chat, not only on their profile. In a server it shows the pronouns they set for that server",
   warning: "Asks Discord for the profile of people whose messages you see, at most 40 an hour, to read their pronouns. Nothing is saved, it is forgotten when Discord closes. Turn off Look up pronouns to stop this",
   version: "1.1.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for UserMessagesPronouns {
   async fn start() -> Result<(), String> {
      let header = marks::add(Hook::Header, marks::Place::AuthorName, 0)
         .map_err(|err| err.name().to_owned())?;
      HEADER.set(Some(header));
      WATCH.set(Some(rest::follow(
         Hook::Profiles,
         &Route::to(Endpoint::Profile).only(Method::Get),
      )));
      Ok(())
   }

   fn draw(tag: Hook, id: u64) -> Option<Drawing> {
      if tag != Hook::Header {
         return None;
      }
      if BOTS.with_borrow(|bots| bots.contains(&id)) {
         return None;
      }
      let options = Options::load();
      if !options.show_own && app::me() == Some(id) {
         return None;
      }
      let place = (screen::here().guild.unwrap_or(NO_SERVER), id);
      if options.look_up && needs_look_up(place) {
         queue(place);
      }
      let pronouns = shown(place)?;
      if pronouns.is_empty() {
         return None;
      }
      Some(Drawing {
         pieces: vec![Piece {
            text:    formatted(&pronouns, options.format),
            color:   Some(MUTED),
            symbols: Vec::new(),
         }],
         wash:   None,
      })
   }

   async fn later(tag: Hook, _id: u64) {
      if tag == Hook::Worker {
         work().await;
      }
   }

   async fn answered(_tag: Hook, request: Request, status: u16, body: &Tree) {
      if status != 200 {
         return;
      }
      let guild = server_of(&request);
      if let Some(user) = body
         .at("")
         .and_then(|profile| learn_profile(guild, &profile))
      {
         redraw(user);
      }
   }

   async fn changed(_key: OptionsKey, _options: Options) {
      HEADER.with_borrow(|header| {
         if let Some(header) = header {
            header.refresh(None);
         }
      });
      screen::toast("Saved");
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn lowercase_folds_lines_and_case() {
      assert_eq!(formatted("She/Her\n Any", Format::Lowercase), "she/her any");
      assert_eq!(formatted("She/Her", Format::AsWritten), "She/Her");
   }

   #[test]
   fn a_server_asks_with_its_id() {
      assert_eq!(profile_path((NO_SERVER, 5)), "/users/5/profile");
      assert_eq!(profile_path((7, 5)), "/users/5/profile?guild_id=7");
   }
}
