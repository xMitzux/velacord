use velacord_sdk::{
   FromJson as _,
   ToJson as _,
};
mod answers;
mod art;
mod community;

use std::{
   cell::RefCell,
   collections::{
      BTreeMap,
      HashSet,
   },
};

use velacord_sdk::{
   Tree,
   app,
   data::Kind,
   marks::{
      self,
      Art,
      Drawing,
      Marker,
      Piece,
      Place,
      Symbol,
   },
   rest::{
      self,
      Endpoint,
      Method,
      Route,
   },
   store,
   web,
};

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "showCustom",
      title = "Badge source",
      about = "In the badge directory, say if a badge comes from Velacord or from the community",
      usual = true
   )]
   show_custom:   bool,
   #[option(
      key = "badgeVault",
      title = "BadgeVault badges",
      about = "Also show badges people made for themselves on BadgeVault",
      usual = false
   )]
   badge_vault:   bool,
   #[option(
      key = "velacordUser",
      title = "Velacord User badge",
      about = "Let other Velacord users see that you use Velacord. Sends your Discord ID to velacord.dev, turning it off deletes it there",
      usual = false
   )]
   velacord_user: bool,
   #[option(
      key = "nextToNames",
      title = "Badge next to names",
      about = "Show Velacord badges next to names in chat, the member list and DMs",
      usual = true
   )]
   next_to_names: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Profiles,
   Fresh,
   Author,
   Members,
   Ask,
}

const API: &str = "https://badges.equicord.org/users";
const TTL: u64 = 6 * 60 * 60 * 1000;
const RETRY_DELAY: u64 = 30 * 1000;
const RETRY_DOUBLINGS: u32 = 7;
const CACHE_KEY: &str = "equibadges";
const CACHED_AT_KEY: &str = "equibadgesat";
const TEAM_API: &str = "https://velacord.dev/badges.json";
const TEAM_CACHE_KEY: &str = "velacordbadges";
const TEAM_FORMAT: u32 = 1;
const TEAM_SOURCE: &str = "Velacord";
const OWN_PAGES: &str = "/users/@me/";
const MEMBERS_API: &str = "https://velacord.dev/api/users";
const HELLO_API: &str = "https://velacord.dev/api/hello";
const MEMBERS_CACHE_KEY: &str = "velacordusers";
const HELLO_KEY: &str = "velacordhello";
const BYE_API: &str = "https://velacord.dev/api/bye";
const TOKEN_KEY: &str = "velacordtoken";
const MEMBER_BADGE: &str = "user";
const MEMBERS_TTL: u64 = 5 * 60 * 1000;
const HELLO_TTL: u64 = 12 * 60 * 60 * 1000;
const SIGN_IN_WAIT: u32 = 5_000;
const NAP: u32 = 60_000;
const SHORTEST_NAP: u32 = 1_000;
const ASK_BATCH: usize = 50;
const MEMBERS_LIMIT: usize = 5_000;
const TIP_MARK: &str = "#velacord-tip=";
const RANKS: [&str; 4] = ["owner", "developer", "team", MEMBER_BADGE];
const CROWN: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill-rule="evenodd" d="M6 2h12a4 4 0 0 1 4 4v12a4 4 0 0 1-4 4H6a4 4 0 0 1-4-4V6a4 4 0 0 1 4-4zM6.2 8.6l3 2.3L12 6.4l2.8 4.5 3-2.3-1.3 6.6H7.5zM7.6 16.4h8.8v1.6H7.6z"/></svg>"#;
const CODE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill-rule="evenodd" d="M6 2h12a4 4 0 0 1 4 4v12a4 4 0 0 1-4 4H6a4 4 0 0 1-4-4V6a4 4 0 0 1 4-4zM9.6 8.2l1.1 1.1L8 12l2.7 2.7-1.1 1.1L5.8 12zM14.4 8.2l3.8 3.8-3.8 3.8-1.1-1.1L16 12l-2.7-2.7z"/></svg>"#;
const SHIELD: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill-rule="evenodd" d="M6 2h12a4 4 0 0 1 4 4v12a4 4 0 0 1-4 4H6a4 4 0 0 1-4-4V6a4 4 0 0 1 4-4zM12 5.5l5 1.9v3.9c0 3.2-2.1 6-5 7-2.9-1-5-3.8-5-7V7.4z"/></svg>"#;
const VEE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill-rule="evenodd" d="M6 2h12a4 4 0 0 1 4 4v12a4 4 0 0 1-4 4H6a4 4 0 0 1-4-4V6a4 4 0 0 1 4-4zM6.6 7.5h2.7L12 13.4l2.7-5.9h2.7L13.3 16.5h-2.6z"/></svg>"#;

const TITLES: [&str; 8] = [
   "contributor",
   "early user",
   "developer",
   "dev",
   "donor",
   "donator",
   "staff",
   "team",
];

#[derive(velacord_sdk::FromJson)]
struct Entries {
   badges: Vec<community::Entry>,
}

#[derive(Clone)]
struct Badge {
   uri:   String,
   name:  String,
   ours:  bool,
   about: Option<String>,
}

impl Badge {
   const fn label(&self) -> &'static str {
      if self.ours { TEAM_SOURCE } else { "Community" }
   }

   fn shown_name(&self) -> String {
      if self.ours && sounds_like_discords(&self.name) {
         format!("{TEAM_SOURCE} {}", self.name)
      } else {
         self.name.clone()
      }
   }
}

fn sounds_like_discords(name: &str) -> bool {
   let name = name.to_lowercase();
   !name.starts_with(&TEAM_SOURCE.to_lowercase())
      && TITLES.iter().any(|title| has_words(&name, title))
}

fn has_words(text: &str, words: &str) -> bool {
   text.match_indices(words).any(|(at, _)| {
      let before = text[..at].chars().next_back();
      let after = text[at + words.len()..].chars().next();
      ![before, after]
         .into_iter()
         .flatten()
         .any(char::is_alphanumeric)
   })
}

#[derive(velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct TeamBadge {
   #[json(leave_out)]
   label:       Option<String>,
   #[json(leave_out)]
   description: Option<String>,
   #[json(leave_out)]
   icon:        Option<String>,
}

#[derive(velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct TeamFile {
   #[json(leave_out)]
   version: Option<u32>,
   #[json(usual)]
   at:      u64,
   #[json(usual)]
   badges:  BTreeMap<String, TeamBadge>,
   #[json(usual)]
   users:   BTreeMap<String, Vec<String>>,
}

impl TeamFile {
   const fn empty() -> Self {
      Self {
         version: None,
         at:      0,
         badges:  BTreeMap::new(),
         users:   BTreeMap::new(),
      }
   }

   fn readable(&self) -> bool {
      self.version == Some(TEAM_FORMAT) && !self.badges.is_empty()
   }

   fn badges_of(&self, user_id: &str, member: bool) -> Vec<Badge> {
      let member_badge = [MEMBER_BADGE.to_owned()];
      let worn = match self.users.get(user_id) {
         Some(worn) if !worn.is_empty() => worn.as_slice(),
         _ if member => member_badge.as_slice(),
         _ => return vec![],
      };
      let mut badges = Vec::new();
      let mut seen = HashSet::new();
      for id in worn {
         let Some(badge) = self.badges.get(id.trim()) else {
            continue;
         };
         let name = badge.label.as_deref().unwrap_or("").trim().to_owned();
         let uri = badge.icon.as_deref().unwrap_or("").trim().to_owned();
         if name.is_empty() || !art::allowed(&uri) || !seen.insert(uri.clone()) {
            continue;
         }
         badges.push(Badge {
            uri,
            name,
            ours: true,
            about: badge
               .description
               .as_deref()
               .map(str::trim)
               .filter(|text| !text.is_empty())
               .map(str::to_owned),
         });
      }
      badges
   }
}

#[derive(velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Members {
   #[json(usual)]
   at:    u64,
   #[json(usual)]
   users: Vec<String>,
}

#[derive(velacord_sdk::ToJson)]
struct Hello {
   id:    String,
   token: bool,
}

#[derive(velacord_sdk::FromJson)]
struct Welcome {
   #[json(usual)]
   token: String,
}

#[derive(velacord_sdk::ToJson)]
struct Bye {
   id:    String,
   token: String,
}

struct State {
   refresh_at:      u64,
   refresh_fails:   u32,
   team:            TeamFile,
   team_refresh_at: u64,
   team_fails:      u32,
   hooks:           Option<(Interceptor, Interceptor)>,
   members:         BTreeMap<String, (bool, u64)>,
   asking:          Vec<u64>,
   fetching:        bool,
   author:          Option<Marker>,
   names:           Option<Marker>,
   greeted:         Option<String>,
   hello:           Option<(String, u64)>,
   tokens:          Vec<(String, String)>,
}

type Interceptor = rest::Watch;

thread_local! {
   static STATE: RefCell<State> = const { RefCell::new(State {
      refresh_at:      0,
      refresh_fails:   0,
      team:            TeamFile::empty(),
      team_refresh_at: 0,
      team_fails:      0,
      hooks:           None,
      members:         BTreeMap::new(),
      asking:          Vec::new(),
      fetching:        false,
      author:          None,
      names:           None,
      greeted:         None,
      hello:           None,
      tokens:          Vec::new(),
   }) };
}

fn read_saved() {
   let cached_at = read_text(CACHED_AT_KEY).and_then(|at| at.parse::<u64>().ok());
   let hello = read_text(HELLO_KEY).and_then(|text| {
      text
         .split_once(':')
         .map(|(who, at)| (who.to_owned(), at.parse::<u64>().unwrap_or(0)))
   });
   let tokens = read_text(TOKEN_KEY)
      .unwrap_or_default()
      .split(',')
      .filter_map(|pair| pair.split_once(':'))
      .map(|(id, token)| (id.to_owned(), token.to_owned()))
      .collect();
   STATE.with_borrow_mut(|state| {
      state.refresh_at = cached_at.map_or(0, |at| at + TTL);
      state.hello = hello;
      state.tokens = tokens;
   });
}

fn has_users(list: &str) -> bool {
   list
      .split_once("\"users\"")
      .and_then(|(_, rest)| {
         rest
            .trim_start()
            .strip_prefix(':')?
            .trim_start()
            .strip_prefix('{')
      })
      .is_some_and(|rest| rest.trim_start().starts_with('"'))
}

fn entries_of<'list>(list: &'list str, user_id: &str) -> Option<&'list str> {
   let key = format!("\"{user_id}\"");
   let (_, users) = list.split_once("\"users\"")?;
   let badges = users
      .match_indices(&key)
      .find_map(|(at, _)| users[at + key.len()..].trim_start().strip_prefix(':'))?;
   whole_list(badges.trim_start())
}

fn whole_list(text: &str) -> Option<&str> {
   let (mut depth, mut quoted, mut escaped) = (0usize, false, false);
   for (at, byte) in text.bytes().enumerate() {
      match byte {
         _ if escaped => escaped = false,
         b'\\' if quoted => escaped = true,
         b'"' => quoted = !quoted,
         _ if quoted => {},
         b'[' | b'{' => depth += 1,
         b']' | b'}' => {
            depth = depth.checked_sub(1)?;
            if depth == 0 {
               return Some(&text[..=at]);
            }
         },
         _ => {},
      }
   }
   None
}

fn retry_wait(fails: u32) -> u64 {
   RETRY_DELAY << fails.min(RETRY_DOUBLINGS)
}

fn retry_users_later() {
   STATE.with_borrow_mut(|state| {
      state.refresh_at = app::clock() + retry_wait(state.refresh_fails);
      state.refresh_fails = state.refresh_fails.saturating_add(1);
   });
}

async fn refresh_users() {
   let response = web::fetch(web::Request {
      method:  web::Method::Get,
      url:     API.to_owned(),
      headers: vec![],
      body:    None,
   })
   .await;
   let list = response
      .ok()
      .filter(|response| response.status == 200)
      .and_then(|response| String::from_utf8(response.body).ok())
      .filter(|list| has_users(list));
   let Some(list) = list else {
      retry_users_later();
      return;
   };
   if let Err(err) = store::write(CACHE_KEY, &list) {
      app::warn(&format!("saving the badge list: {}", err.name()));
      retry_users_later();
      return;
   }
   save_text(CACHED_AT_KEY, &app::clock().to_string());
   STATE.with_borrow_mut(|state| {
      state.refresh_at = app::clock() + TTL;
      state.refresh_fails = 0;
   });
}

fn read_team_cache() {
   let Some(json) = store::read(TEAM_CACHE_KEY) else {
      return;
   };
   let Some(cached) = TeamFile::parse(&json) else {
      return;
   };
   if !cached.readable() {
      return;
   }
   STATE.with_borrow_mut(|state| {
      state.team_refresh_at = cached.at + TTL;
      state.team = cached;
   });
}

async fn refresh_team() {
   let retry_later = || {
      STATE.with_borrow_mut(|state| {
         state.team_refresh_at = app::clock() + retry_wait(state.team_fails);
         state.team_fails = state.team_fails.saturating_add(1);
      });
   };
   let response = web::fetch(web::Request {
      method:  web::Method::Get,
      url:     TEAM_API.to_owned(),
      headers: vec![],
      body:    None,
   })
   .await;
   let Ok(response) = response else {
      app::note("Velacord badges are offline, using the saved list");
      retry_later();
      return;
   };
   if response.status != 200 {
      app::note(&format!(
         "Velacord badges answered {}, using the saved list",
         response.status
      ));
      retry_later();
      return;
   }
   let body = String::from_utf8_lossy(&response.body);
   let Some(mut team) = TeamFile::parse(&body).filter(TeamFile::readable) else {
      app::warn("Velacord badges came back in a format this version cannot read");
      retry_later();
      return;
   };
   team.at = app::clock();
   if let Err(err) = store::save(TEAM_CACHE_KEY, &team) {
      app::warn(&format!("saving the Velacord badge cache: {}", err.name()));
   }
   STATE.with_borrow_mut(|state| {
      state.team = team;
      state.team_refresh_at = app::clock() + TTL;
      state.team_fails = 0;
   });
   redraw(None);
}

async fn is_member(user_id: &str) -> bool {
   if app::me().is_some_and(|me| me.to_string() == user_id) {
      return Options::load().velacord_user;
   }
   let cached = STATE.with_borrow(|state| state.members.get(user_id).copied());
   if let Some((member, until)) = cached
      && app::clock() < until
   {
      return member;
   }
   let Ok(response) = web::fetch(web::Request {
      method:  web::Method::Get,
      url:     format!("{MEMBERS_API}?ids={user_id}"),
      headers: vec![],
      body:    None,
   })
   .await
   else {
      return cached.is_some_and(|(member, _)| member);
   };
   if response.status != 200 {
      return cached.is_some_and(|(member, _)| member);
   }
   let member = Members::parse(&String::from_utf8_lossy(&response.body))
      .is_some_and(|list| list.users.iter().any(|id| id == user_id));
   STATE.with_borrow_mut(|state| {
      if state.members.len() > 5_000 {
         state.members.clear();
      }
      state
         .members
         .insert(user_id.to_owned(), (member, app::clock() + MEMBERS_TTL));
   });
   member
}

fn read_text(key: &str) -> Option<String> {
   store::read(key).map(|json| json.trim_matches('"').to_owned())
}

fn save_text(key: &str, text: &str) {
   if let Err(err) = store::write(key, &format!("\"{text}\"")) {
      app::warn(&format!("saving {key}: {}", err.name()));
   }
}

fn tokens() -> Vec<(String, String)> {
   STATE.with_borrow(|state| state.tokens.clone())
}

fn keep_tokens(tokens: &[(String, String)]) {
   STATE.with_borrow_mut(|state| state.tokens = tokens.to_vec());
   if tokens.is_empty() {
      store::forget(TOKEN_KEY);
      return;
   }
   let text = tokens
      .iter()
      .map(|(id, token)| format!("{id}:{token}"))
      .collect::<Vec<_>>()
      .join(",");
   save_text(TOKEN_KEY, &text);
}

async fn send(url: &str, body: String) -> Option<(u16, String)> {
   web::fetch(web::Request {
      method:  web::Method::Post,
      url:     url.to_owned(),
      headers: vec![("content-type".to_owned(), "application/json".to_owned())],
      body:    Some(body.into_bytes()),
   })
   .await
   .ok()
   .map(|response| {
      (
         response.status,
         String::from_utf8_lossy(&response.body).into_owned(),
      )
   })
}

async fn say_hello(id: String) {
   let last = STATE.with_borrow(|state| state.hello.clone());
   let greeted = STATE.with_borrow(|state| state.greeted.as_deref() == Some(id.as_str()));
   if greeted
      && last
         .as_ref()
         .is_some_and(|(who, at)| *who == id && app::clock() < at + HELLO_TTL)
   {
      return;
   }
   let Some((200, body)) = send(
      HELLO_API,
      Hello {
         id:    id.clone(),
         token: true,
      }
      .to_json(),
   )
   .await
   else {
      return;
   };
   if let Some(welcome) = Welcome::parse(&body)
      && !welcome.token.is_empty()
   {
      let mut known = tokens();
      known.retain(|(who, _)| *who != id);
      known.push((id.clone(), welcome.token));
      keep_tokens(&known);
   }
   let at = app::clock();
   save_text(HELLO_KEY, &format!("{id}:{at}"));
   STATE.with_borrow_mut(|state| {
      state.hello = Some((id.clone(), at));
      state.greeted = Some(id);
   });
}

async fn say_goodbye() {
   let mut left = Vec::new();
   for (id, token) in tokens() {
      let answer = send(
         BYE_API,
         Bye {
            id:    id.clone(),
            token: token.clone(),
         }
         .to_json(),
      )
      .await;
      if !matches!(answer, Some((200 | 403, _))) {
         left.push((id, token));
      }
   }
   keep_tokens(&left);
   store::forget(HELLO_KEY);
   STATE.with_borrow_mut(|state| {
      state.hello = None;
      state.greeted = None;
   });
}

async fn keep_lists_fresh() -> u32 {
   if app::clock() >= STATE.with_borrow(|state| state.team_refresh_at) {
      refresh_team().await;
   }
   if app::clock() >= STATE.with_borrow(|state| state.refresh_at) {
      refresh_users().await;
   }
   nap_until(
      STATE.with_borrow(|state| state.refresh_at.min(state.team_refresh_at)),
      app::clock(),
   )
}

fn nap_until(due: u64, at: u64) -> u32 {
   u32::try_from(due.saturating_sub(at))
      .unwrap_or(NAP)
      .clamp(SHORTEST_NAP, NAP)
}

async fn keep_fresh() {
   loop {
      let nap = keep_lists_fresh().await;
      if Options::load().velacord_user {
         if let Some(me) = app::me() {
            say_hello(me.to_string()).await;
         } else {
            app::sleep(SIGN_IN_WAIT).await;
            continue;
         }
      } else if !tokens().is_empty() {
         say_goodbye().await;
      }
      recheck_shown_members();
      app::sleep(nap).await;
   }
}

fn badges_for(user_id: &str, member: bool) -> Vec<Badge> {
   let badge_vault = Options::load().badge_vault;
   let mut badges = STATE.with_borrow(|state| state.team.badges_of(user_id, member));
   let entries = store::read(CACHE_KEY)
      .and_then(|list| Entries::parse(&format!("{{\"badges\":{}}}", entries_of(&list, user_id)?)))
      .map(|entries| entries.badges)
      .unwrap_or_default();
   for badge in community::badges(&entries, badge_vault) {
      if badges.iter().all(|shown| shown.uri != badge.uri) {
         badges.push(badge);
      }
   }
   badges
}

fn sync_names(on: bool) {
   STATE.with_borrow_mut(|state| {
      for (slot, hook, place) in [
         (&mut state.author, Hook::Author, Place::AuthorName),
         (&mut state.names, Hook::Members, Place::MemberName),
      ] {
         if !on {
            *slot = None;
         } else if slot.is_none() {
            match marks::add(hook, place, 0) {
               Ok(decorator) => *slot = Some(decorator),
               Err(err) => app::note(&format!("{} badges are off: {}", place.name(), err.name())),
            }
         }
      }
   });
}

fn redraw(user: Option<u64>) {
   STATE.with_borrow(|state| {
      for decorator in [&state.author, &state.names].into_iter().flatten() {
         decorator.refresh(user);
      }
   });
}

fn known_member(state: &mut State, id: u64) -> bool {
   let key = id.to_string();
   let known = state.members.get(&key).copied();
   if known.is_none_or(|(_, until)| app::clock() >= until) && !state.asking.contains(&id) {
      state.asking.push(id);
      if !state.fetching {
         state.fetching = true;
         app::later(Hook::Ask, 0);
      }
   }
   known.is_some_and(|(member, _)| member)
}

fn keep_answer(
   members: &mut BTreeMap<String, (bool, u64)>,
   asked: &[u64],
   found: Option<&HashSet<String>>,
   at: u64,
) -> Vec<u64> {
   if members.len() >= MEMBERS_LIMIT {
      members.clear();
   }
   let mut changed = Vec::new();
   for id in asked {
      let key = id.to_string();
      let was = members.get(&key).is_some_and(|(member, _)| *member);
      let (member, until) = match found {
         Some(found) => (found.contains(&key), at + MEMBERS_TTL),
         None => (was, at + RETRY_DELAY),
      };
      if member != was {
         changed.push(*id);
      }
      members.insert(key, (member, until));
   }
   changed
}

fn recheck_shown_members() {
   let due = STATE.with_borrow(|state| {
      let at = app::clock();
      state
         .members
         .iter()
         .filter(|(_, (member, until))| *member && at >= *until)
         .filter_map(|(key, _)| key.parse::<u64>().ok())
         .collect::<Vec<_>>()
   });
   STATE.with_borrow_mut(|state| {
      for id in due {
         known_member(state, id);
      }
   });
}

async fn ask_members() {
   loop {
      let batch = STATE.with_borrow_mut(|state| {
         let take = state.asking.len().min(ASK_BATCH);
         let batch = state.asking.drain(..take).collect::<Vec<_>>();
         state.fetching = !batch.is_empty();
         batch
      });
      if batch.is_empty() {
         return;
      }
      let ids = batch
         .iter()
         .map(u64::to_string)
         .collect::<Vec<_>>()
         .join(",");
      let found = web::fetch(web::Request {
         method:  web::Method::Get,
         url:     format!("{MEMBERS_API}?ids={ids}"),
         headers: vec![],
         body:    None,
      })
      .await
      .ok()
      .filter(|response| response.status == 200)
      .and_then(|response| Members::parse(&String::from_utf8_lossy(&response.body)))
      .map(|list| {
         list
            .users
            .into_iter()
            .map(|id| id.trim().to_owned())
            .collect::<HashSet<_>>()
      });
      let changed = STATE.with_borrow_mut(|state| {
         keep_answer(&mut state.members, &batch, found.as_ref(), app::clock())
      });
      for id in changed {
         redraw(Some(id));
      }
   }
}

fn rank_of(state: &mut State, id: u64) -> Option<&'static str> {
   let worn = state
      .team
      .users
      .get(&id.to_string())
      .cloned()
      .unwrap_or_default();
   if let Some(rank) = RANKS
      .iter()
      .copied()
      .find(|rank| worn.iter().any(|badge| badge.trim() == *rank))
   {
      return Some(rank);
   }
   let me = app::me() == Some(id);
   let member = if me {
      Options::load().velacord_user
   } else {
      known_member(state, id)
   };
   member.then_some(MEMBER_BADGE)
}

fn name_glyph(state: &State, rank: &str) -> Symbol {
   let (art, color) = match rank {
      "owner" => (CROWN, 0xFFF6_C453),
      "developer" => (CODE, 0xFFB7_9CFF),
      "team" => (SHIELD, 0xFF6D_8DFF),
      _ => (VEE, 0xFF8B_5CF6),
   };
   let badge = state.team.badges.get(rank);
   let icon = badge
      .and_then(|badge| badge.icon.as_deref())
      .map(str::trim)
      .filter(|icon| art::allowed(icon));
   let label = badge
      .and_then(|badge| badge.label.as_deref())
      .unwrap_or("Velacord")
      .trim();
   let tip = match badge
      .and_then(|badge| badge.description.as_deref())
      .map(str::trim)
   {
      Some(about) if !about.is_empty() => format!("{label} \u{2014} {about}"),
      _ => label.to_owned(),
   };
   Symbol {
      art:   Art::Still(art.to_owned()),
      color: Some(color),
      link:  icon.map(|icon| format!("{icon}{TIP_MARK}{tip}")),
   }
}

struct GlobalBadges;

#[velacord_sdk::plugin(options: Options, tags: Hook, description: "Shows the Velacord and community badges other people have. Your own badge is off until you turn it on", version: "0.8.9", author: "Velacord", warning: "Only if you turn on your own Velacord badge, tells velacord.dev your Discord ID so others can see it. To show badges it sends the IDs of people on your screen to velacord.dev, and downloads the list of community badges from an external badge service. That service sees your IP address, but not whose profile you open. The badge pictures load from the sites that host them, and those see your IP address and which picture was loaded. The badge list, and a key that lets Velacord delete your ID again, are saved on this PC")]
impl Plugin for GlobalBadges {
   async fn start() -> Result<(), String> {
      read_saved();
      read_team_cache();
      store::forget(MEMBERS_CACHE_KEY);
      let profile = rest::hold_answers(
         Hook::Profiles,
         &Route::to(Endpoint::Profile).only(Method::Get),
      );
      let badges = rest::hold_answers(
         Hook::Profiles,
         &Route::to(Endpoint::Badges).only(Method::Get),
      );
      STATE.with_borrow_mut(|state| state.hooks = Some((profile, badges)));
      sync_names(Options::load().next_to_names);
      app::later(Hook::Fresh, 0);
      Ok(())
   }

   fn draw(_tag: Hook, id: u64) -> Option<Drawing> {
      let icon = STATE.with_borrow_mut(|state| {
         let rank = rank_of(state, id)?;
         Some(name_glyph(state, rank))
      })?;
      Some(Drawing {
         pieces: vec![Piece {
            text:    String::new(),
            color:   None,
            symbols: vec![icon],
         }],
         wash:   None,
      })
   }

   async fn later(tag: Hook, _id: u64) {
      match tag {
         Hook::Fresh => keep_fresh().await,
         Hook::Ask => ask_members().await,
         _ => {},
      }
   }

   async fn held(
      _tag: Hook,
      request: rest::Request,
      status: u16,
      body: &Tree,
   ) -> Option<(u16, String)> {
      let directory = request.endpoint.as_deref() == Some(Endpoint::Badges.name());
      let person = request.user?;
      if directory && request.path.starts_with(OWN_PAGES) {
         return None;
      }
      let answer = match status {
         200..300 => Some(body.at("").filter(|answer| answer.sort() == Kind::Object)?),
         404 if directory => None,
         _ => return None,
      };
      let person = person.to_string();
      let badges = badges_for(&person, is_member(&person).await);
      if badges.is_empty() {
         return None;
      }
      let ours = if directory {
         answers::for_directory(&badges, Options::load().show_custom)
      } else {
         answers::for_profile(&badges)
      };
      let Some(answer) = answer else {
         return Some((200, format!("{{\"badges\":{ours}}}")));
      };
      let theirs = answer
         .at("badges")
         .filter(|badges| badges.sort() == Kind::List)
         .map_or_else(String::new, |badges| badges.json(false));
      if !answer.change("badges", &answers::in_front(&ours, &theirs)) {
         app::warn("the badges could not be put into Discord's answer");
      }
      None
   }

   async fn changed(key: OptionsKey, options: Options) {
      match key {
         OptionsKey::NextToNames => sync_names(options.next_to_names),
         OptionsKey::VelacordUser => {
            redraw(app::me());
            if !options.velacord_user {
               say_goodbye().await;
            } else if let Some(me) = app::me() {
               say_hello(me.to_string()).await;
            }
         },
         _ => {},
      }
   }
}

#[cfg(test)]
mod tests {
   use std::collections::{
      BTreeMap,
      HashSet,
   };

   use super::{
      Badge,
      MEMBERS_TTL,
      NAP,
      RETRY_DELAY,
      SHORTEST_NAP,
      entries_of,
      has_users,
      keep_answer,
      nap_until,
      retry_wait,
   };

   #[test]
   fn the_loop_wakes_up_when_a_list_is_due() {
      assert_eq!(nap_until(1_000 + RETRY_DELAY, 1_000), 30_000);
      assert_eq!(nap_until(1_000 + 4 * RETRY_DELAY, 1_000), NAP);
      assert_eq!(nap_until(u64::MAX, 1_000), NAP);
      assert_eq!(nap_until(0, 1_000), SHORTEST_NAP);
   }

   #[test]
   fn velacord_badges_dont_look_like_discords() {
      let shown = |ours, name: &str| {
         Badge {
            uri: String::new(),
            name: name.to_owned(),
            ours,
            about: None,
         }
         .shown_name()
      };
      assert_eq!(shown(true, "Developer"), "Velacord Developer");
      assert_eq!(shown(true, "Our EARLY user!"), "Velacord Our EARLY user!");
      for kept in [
         "Velacord Developer",
         "Velacord Owner",
         "Owner",
         "Devil",
         "Steam",
         "Early Users",
      ] {
         assert_eq!(shown(true, kept), kept);
      }
      assert_eq!(shown(false, "Developer"), "Developer");
   }

   #[test]
   fn a_service_that_stays_away_is_asked_less_and_less() {
      assert_eq!(retry_wait(0), RETRY_DELAY);
      assert_eq!(retry_wait(3), 8 * RETRY_DELAY);
      assert_eq!(retry_wait(400), 64 * 60 * 1000);
   }

   #[test]
   fn one_person_is_found_in_the_whole_list() {
      let new = r#"{"status":200,"totalUsers":2,"users":{"1":[{"tooltip":"a \"]\" b","mod":"x","badge":"u"},{"mod":"y"}],"12":[{"tooltip":"1","mod":"z"}],"3":[]}}"#;
      let old = r#"{"at":5,"users":{"12":[{"mod":"z","tooltip":"1"}],"1":[{"mod":"x","tooltip":"a \"]\" b"},{"mod":"y"}]}}"#;
      for list in [new, old] {
         assert!(has_users(list));
         let found = entries_of(list, "1").expect("the first person");
         assert!(
            found.starts_with(r#"[{""#) && found.ends_with(r#"{"mod":"y"}]"#),
            "{found}"
         );
         assert!(entries_of(list, "12").is_some_and(|found| found.contains(r#""mod":"z""#)));
         assert_eq!(entries_of(list, "2"), None);
      }
      assert_eq!(entries_of(new, "3"), Some("[]"));
      assert_eq!(entries_of(r#"{"users":{"5":[{"mod":"x""#, "5"), None);
      assert!(!has_users(r#"{"users":{}}"#) && !has_users("<html>"));
   }

   #[test]
   fn a_badge_goes_away_when_it_was_turned_off() {
      let mut members = BTreeMap::from([("7".to_owned(), (true, 100))]);
      let changed = keep_answer(&mut members, &[7], Some(&HashSet::new()), 200);
      assert_eq!(changed, vec![7]);
      assert_eq!(members["7"], (false, 200 + MEMBERS_TTL));
   }

   #[test]
   fn a_badge_stays_when_the_server_does_not_answer() {
      let mut members = BTreeMap::from([("7".to_owned(), (true, 100))]);
      let changed = keep_answer(&mut members, &[7], None, 200);
      assert!(changed.is_empty());
      assert_eq!(members["7"], (true, 200 + RETRY_DELAY));
   }

   #[test]
   fn a_new_badge_shows_up() {
      let mut members = BTreeMap::new();
      let changed = keep_answer(
         &mut members,
         &[7, 8],
         Some(&HashSet::from(["7".to_owned()])),
         200,
      );
      assert_eq!(changed, vec![7]);
      assert_eq!(members["8"], (false, 200 + MEMBERS_TTL));
   }
}
