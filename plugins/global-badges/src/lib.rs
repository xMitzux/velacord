use std::{
   cell::RefCell,
   collections::{
      BTreeMap,
      HashSet,
   },
};

use velacord::plugin::{
   discord::{
      Method,
      Request as DiscordRequest,
      Response,
      Route,
   },
   discord_write::intercept_responses,
   entities::Body,
   host::{
      current_user,
      defer,
      now,
      sleep,
   },
   http::{
      Method as HttpMethod,
      Request as HttpRequest,
   },
   json::Value,
   log::{
      Level,
      write,
   },
   storage,
   ui::{
      Decorator,
      Glyph,
      GlyphArt,
      Piece,
      Rendered,
      decorate,
   },
};
use velacord_sdk::{
   Api,
   Decoration,
};

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "showCustom",
      title = "Badge source",
      description = "Label community badges in Badge Directory",
      default = true
   )]
   show_custom: bool,
   #[setting(
      key = "badgeVault",
      title = "BadgeVault badges",
      description = "Show BadgeVault badges, which any user can make",
      default = false
   )]
   badge_vault: bool,
   #[setting(
      key = "velacordUser",
      title = "Velacord User badge",
      description = "Let other Velacord users see that you use Velacord. Sends your Discord ID to velacord.dev, turning it off deletes it there",
      default = false
   )]
   velacord_user: bool,
   #[setting(
      key = "nextToNames",
      title = "Badge next to names",
      description = "Show Velacord badges next to names in chat, the member list and DMs",
      default = true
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
const BADGE_ID_BASE: u64 = 900_000;
const CACHE_KEY: &str = "equibadges";
const CACHED_AT_KEY: &str = "equibadgesat";
const TEAM_API: &str = "https://velacord.dev/badges.json";
const TEAM_CACHE_KEY: &str = "velacordbadges";
const TEAM_FORMAT: u32 = 1;
const TEAM_SOURCE: &str = "Velacord";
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
const ASK_BATCH: usize = 50;
const MEMBERS_LIMIT: usize = 5_000;
const TIP_MARK: &str = "#velacord-tip=";
const RANKS: [&str; 4] = ["owner", "developer", "team", MEMBER_BADGE];
const CROWN: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill-rule="evenodd" d="M6 2h12a4 4 0 0 1 4 4v12a4 4 0 0 1-4 4H6a4 4 0 0 1-4-4V6a4 4 0 0 1 4-4zM6.2 8.6l3 2.3L12 6.4l2.8 4.5 3-2.3-1.3 6.6H7.5zM7.6 16.4h8.8v1.6H7.6z"/></svg>"#;
const CODE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill-rule="evenodd" d="M6 2h12a4 4 0 0 1 4 4v12a4 4 0 0 1-4 4H6a4 4 0 0 1-4-4V6a4 4 0 0 1 4-4zM9.6 8.2l1.1 1.1L8 12l2.7 2.7-1.1 1.1L5.8 12zM14.4 8.2l3.8 3.8-3.8 3.8-1.1-1.1L16 12l-2.7-2.7z"/></svg>"#;
const SHIELD: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill-rule="evenodd" d="M6 2h12a4 4 0 0 1 4 4v12a4 4 0 0 1-4 4H6a4 4 0 0 1-4-4V6a4 4 0 0 1 4-4zM12 5.5l5 1.9v3.9c0 3.2-2.1 6-5 7-2.9-1-5-3.8-5-7V7.4z"/></svg>"#;
const VEE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill-rule="evenodd" d="M6 2h12a4 4 0 0 1 4 4v12a4 4 0 0 1-4 4H6a4 4 0 0 1-4-4V6a4 4 0 0 1 4-4zM6.6 7.5h2.7L12 13.4l2.7-5.9h2.7L13.3 16.5h-2.6z"/></svg>"#;

const ART_OVERRIDES: [(&str, &str); 1] = [(
   "vencord:vencord contributor",
   "https://cdn.discordapp.com/emojis/1562267648857997356.webp?size=128",
)];

const ART_HOSTS: [&str; 7] = [
   "velacord.dev",
   "*.equicord.org",
   "badges.vencord.dev",
   "gb.obamabot.me",
   "nekocord.dev",
   "codeberg.org",
   "paicord.llsc12.me",
];

const PROVIDER_NAMES: [(&str, &str); 17] = [
   ("aliucord", "Aliucord"),
   ("equicord", "Equicord"),
   ("nekocord", "Nekocord"),
   ("raincord", "Raincord"),
   ("replugged", "Replugged"),
   ("reviewdb", "ReviewDB"),
   ("vencord", "Vencord"),
   ("enmity", "Enmity"),
   ("velocity", "Velocity"),
   ("aero", "Aero"),
   ("goosemod", "GooseMod"),
   ("vendroidenhanced", "Vendroid Enhanced"),
   ("paicord", "Paicord"),
   ("revenge", "Revenge"),
   ("betterdiscord", "BetterDiscord"),
   ("record", "ReCord"),
   ("bunny", "Bunny"),
];

#[derive(velacord_sdk::FromJson)]
struct BadgeEntry {
   #[json(rename = "mod")]
   mod_name: Option<String>,
   badge:    Option<String>,
   tooltip:  Option<String>,
}

#[derive(velacord_sdk::FromJson)]
struct Entries {
   badges: Vec<BadgeEntry>,
}

#[derive(Clone)]
struct Badge {
   uri:    String,
   name:   String,
   source: String,
   about:  Option<String>,
}

impl Badge {
   fn id(&self) -> u64 {
      let mut hash: u32 = 2166136261;
      for ch in self.uri.chars() {
         hash ^= ch as u32;
         hash = hash.wrapping_mul(16777619);
      }
      BADGE_ID_BASE + u64::from(hash % 1_000_000_000)
   }

   fn animated(&self) -> bool {
      let lower = self.uri.to_ascii_lowercase();
      let bytes = lower.as_bytes();
      for (i, _) in lower.match_indices(".gif") {
         let after = i + 4;
         if after >= bytes.len() || matches!(bytes[after], b'?' | b'#') {
            return true;
         }
      }
      for (i, _) in lower.match_indices(".webp") {
         let after = i + 5;
         if after >= bytes.len() || matches!(bytes[after], b'?' | b'#') {
            return true;
         }
      }
      false
   }

   fn url(&self, animated: bool) -> String {
      format!(
         "https://cdn.discordapp.com/badge-icons/phx_u_{}{}",
         to_hex(&self.uri),
         if animated { ".gif" } else { ".png" }
      )
   }

   fn label(&self) -> &str {
      if self.source == TEAM_SOURCE { TEAM_SOURCE } else { "Community" }
   }

   fn display_name(&self) -> String {
      if self.source == TEAM_SOURCE
         && role_badge(&self.name)
         && !self
            .name
            .to_ascii_lowercase()
            .starts_with(&self.source.to_ascii_lowercase())
      {
         format!("{} {}", self.source, self.name)
      } else {
         self.name.clone()
      }
   }
}

fn allowed_art(uri: &str) -> bool {
   let lower = uri.to_ascii_lowercase();
   let Some(rest) = lower.strip_prefix("https://") else {
      return false;
   };
   let Some(end) = rest.find(['/', ':', '?', '#']) else {
      return false;
   };
   let host = &rest[..end];
   if host.is_empty() {
      return false;
   }
   host == "cdn.discordapp.com"
      || ART_HOSTS.iter().any(|allowed| {
         if allowed.starts_with("*.") {
            host.ends_with(&allowed[1..])
         } else {
            host == *allowed
         }
      })
}

fn to_hex(text: &str) -> String {
   let mut out = String::with_capacity(text.len() * 2);
   for ch in text.chars() {
      out.push_str(&format!("{:02x}", ch as u32));
   }
   out
}

fn provider_name(mod_name: &str) -> String {
   PROVIDER_NAMES
      .iter()
      .find(|(key, _)| *key == mod_name)
      .map(|(_, name)| (*name).to_owned())
      .unwrap_or_else(|| mod_name.to_owned())
}

fn parse_badges(entries: &[BadgeEntry], badge_vault: bool) -> Vec<Badge> {
   let mut badges = Vec::new();
   let mut seen = HashSet::new();
   for entry in entries {
      let Some(mod_raw) = entry.mod_name.as_deref() else {
         continue;
      };
      let mod_name = mod_raw.trim().to_ascii_lowercase();
      if mod_name.is_empty() || mod_name == "discord" {
         continue;
      }
      if mod_name == "badgevault" && !badge_vault {
         continue;
      }
      let source = provider_name(&mod_name);
      let Some(tooltip_raw) = entry.tooltip.as_deref() else {
         continue;
      };
      let name = tooltip_raw.trim().to_owned();
      let uri = ART_OVERRIDES
         .iter()
         .find(|(key, _)| *key == format!("{mod_name}:{}", name.to_ascii_lowercase()))
         .map(|(_, uri)| (*uri).to_owned())
         .unwrap_or_else(|| entry.badge.as_deref().unwrap_or("").trim().to_owned());
      if name.is_empty() || !allowed_art(&uri) || !seen.insert(uri.clone()) {
         continue;
      }
      badges.push(Badge {
         uri,
         name,
         source,
         about: None,
      });
   }
   badges
}

#[derive(velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct TeamBadge {
   #[json(skip_if_none)]
   label:       Option<String>,
   #[json(skip_if_none)]
   description: Option<String>,
   #[json(skip_if_none)]
   icon:        Option<String>,
}

#[derive(velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct TeamFile {
   #[json(skip_if_none)]
   version: Option<u32>,
   #[json(default)]
   at:      u64,
   #[json(default)]
   badges:  BTreeMap<String, TeamBadge>,
   #[json(default)]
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
         if name.is_empty() || !allowed_art(&uri) || !seen.insert(uri.clone()) {
            continue;
         }
         badges.push(Badge {
            uri,
            name,
            source: TEAM_SOURCE.to_owned(),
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

#[derive(velacord_sdk::ToJson)]
struct ProfileBadge {
   id:              String,
   description:     String,
   icon:            String,
   simple_icon_url: String,
}

#[derive(velacord_sdk::ToJson)]
struct BadgesEntry {
   badge_id:                  u64,
   name:                      String,
   description:               String,
   rarity:                    u32,
   simple_icon_url:           String,
   simple_icon_raster_url:    String,
   complex_icon_static_url:   String,
   is_earnable:               bool,
   owned:                     bool,
   hidden:                    bool,
   #[json(skip_if_none)]
   info_label:                Option<String>,
   #[json(skip_if_none)]
   complex_icon_animated_url: Option<String>,
}

fn injected_badges(data: &mut Value, injected: Vec<String>) -> String {
   let mut items = injected;
   if let Some(existing) = data.get("badges") {
      items.extend(existing.items().into_iter().map(|item| item.to_text()));
   }
   let array = format!("[{}]", items.join(","));
   let _ = data.set("badges", &array);
   data.to_text()
}

fn role_badge(name: &str) -> bool {
   let lower = name.to_ascii_lowercase();
   for term in [
      "contributor",
      "early user",
      "developer",
      "dev",
      "donor",
      "donator",
      "staff",
      "team",
   ] {
      let mut start = 0;
      while let Some(at) = lower[start..].find(term) {
         let pos = start + at;
         let before = pos
            .checked_sub(1)
            .map(|i| lower.as_bytes()[i])
            .unwrap_or(b' ');
         let after = pos + term.len();
         let after_char = lower.as_bytes().get(after).copied().unwrap_or(b' ');
         if !before.is_ascii_alphanumeric() && !after_char.is_ascii_alphanumeric() {
            return true;
         }
         start = after;
      }
   }
   false
}

#[derive(velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Members {
   #[json(default)]
   at:    u64,
   #[json(default)]
   users: Vec<String>,
}

#[derive(velacord_sdk::ToJson)]
struct Hello {
   id:    String,
   token: bool,
}

#[derive(velacord_sdk::FromJson)]
struct Welcome {
   #[json(default)]
   token: String,
}

#[derive(velacord_sdk::ToJson)]
struct Bye {
   id:    String,
   token: String,
}

struct State {
   refresh_at:      u64,
   team:            TeamFile,
   team_refresh_at: u64,
   hooks:           Option<(Interceptor, Interceptor)>,
   members:         BTreeMap<String, (bool, u64)>,
   asking:          Vec<u64>,
   fetching:        bool,
   author:          Option<Decorator>,
   names:           Option<Decorator>,
   greeted:         Option<String>,
   hello:           Option<(String, u64)>,
   tokens:          Vec<(String, String)>,
}

type Interceptor = velacord::plugin::discord::Interceptor;

thread_local! {
   static STATE: RefCell<State> = const { RefCell::new(State {
      refresh_at:      0,
      team:            TeamFile::empty(),
      team_refresh_at: 0,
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
      text.split_once(':')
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
      .and_then(|(_, rest)| rest.trim_start().strip_prefix(':')?.trim_start().strip_prefix('{'))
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

async fn refresh_users() {
   let response = velacord::plugin::http::fetch(HttpRequest {
      method:  HttpMethod::Get,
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
      STATE.with_borrow_mut(|state| state.refresh_at = now() + RETRY_DELAY);
      return;
   };
   if let Err(err) = storage::set(CACHE_KEY, &list) {
      write(Level::Warn, &format!("saving the badge list: {}", err.name()));
      return;
   }
   save_text(CACHED_AT_KEY, &now().to_string());
   STATE.with_borrow_mut(|state| state.refresh_at = now() + TTL);
}

fn read_team_cache() {
   let Some(json) = storage::get(TEAM_CACHE_KEY) else {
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
      STATE.with_borrow_mut(|state| state.team_refresh_at = now() + RETRY_DELAY);
   };
   let response = velacord::plugin::http::fetch(HttpRequest {
      method:  HttpMethod::Get,
      url:     TEAM_API.to_owned(),
      headers: vec![],
      body:    None,
   })
   .await;
   let Ok(response) = response else {
      write(Level::Info, "Velacord badges are offline, using the saved list");
      retry_later();
      return;
   };
   if response.status != 200 {
      write(
         Level::Info,
         &format!("Velacord badges answered {}, using the saved list", response.status),
      );
      retry_later();
      return;
   }
   let body = String::from_utf8_lossy(&response.body);
   let Some(mut team) = TeamFile::parse(&body).filter(TeamFile::readable) else {
      write(Level::Warn, "Velacord badges came back in a format this version cannot read");
      retry_later();
      return;
   };
   team.at = now();
   if let Err(err) = storage::set(TEAM_CACHE_KEY, &team.to_json()) {
      write(
         Level::Warn,
         &format!("saving the Velacord badge cache: {}", err.name()),
      );
   }
   STATE.with_borrow_mut(|state| {
      state.team = team;
      state.team_refresh_at = now() + TTL;
   });
   redraw(None);
}

async fn is_member(user_id: &str) -> bool {
   if current_user().is_some_and(|me| me.to_string() == user_id) {
      return Options::load().velacord_user;
   }
   let cached = STATE.with_borrow(|state| state.members.get(user_id).copied());
   if let Some((member, until)) = cached
      && now() < until
   {
      return member;
   }
   let Ok(response) = velacord::plugin::http::fetch(HttpRequest {
      method:  HttpMethod::Get,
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
      state.members.insert(user_id.to_owned(), (member, now() + MEMBERS_TTL));
   });
   member
}

fn read_text(key: &str) -> Option<String> {
   storage::get(key).map(|json| json.trim_matches('"').to_owned())
}

fn save_text(key: &str, text: &str) {
   if let Err(err) = storage::set(key, &format!("\"{text}\"")) {
      write(Level::Warn, &format!("saving {key}: {}", err.name()));
   }
}

fn tokens() -> Vec<(String, String)> {
   STATE.with_borrow(|state| state.tokens.clone())
}

fn keep_tokens(tokens: &[(String, String)]) {
   STATE.with_borrow_mut(|state| state.tokens = tokens.to_vec());
   if tokens.is_empty() {
      storage::delete(TOKEN_KEY);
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
   velacord::plugin::http::fetch(HttpRequest {
      method:  HttpMethod::Post,
      url:     url.to_owned(),
      headers: vec![("content-type".to_owned(), "application/json".to_owned())],
      body:    Some(body.into_bytes()),
   })
   .await
   .ok()
   .map(|response| (response.status, String::from_utf8_lossy(&response.body).into_owned()))
}

async fn say_hello(id: String) {
   let last = STATE.with_borrow(|state| state.hello.clone());
   let greeted = STATE.with_borrow(|state| state.greeted.as_deref() == Some(id.as_str()));
   if greeted && last.as_ref().is_some_and(|(who, at)| *who == id && now() < at + HELLO_TTL) {
      return;
   }
   let Some((200, body)) = send(HELLO_API, Hello { id: id.clone(), token: true }.to_json()).await else {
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
   let at = now();
   save_text(HELLO_KEY, &format!("{id}:{at}"));
   STATE.with_borrow_mut(|state| {
      state.hello = Some((id.clone(), at));
      state.greeted = Some(id);
   });
}

async fn say_goodbye() {
   let mut left = Vec::new();
   for (id, token) in tokens() {
      let answer = send(BYE_API, Bye { id: id.clone(), token: token.clone() }.to_json()).await;
      if !matches!(answer, Some((200 | 403, _))) {
         left.push((id, token));
      }
   }
   keep_tokens(&left);
   storage::delete(HELLO_KEY);
   STATE.with_borrow_mut(|state| {
      state.hello = None;
      state.greeted = None;
   });
}

async fn keep_members_fresh() {
   loop {
      if Options::load().velacord_user {
         if let Some(me) = current_user() {
            say_hello(me.to_string()).await;
         } else {
            sleep(SIGN_IN_WAIT).await;
            continue;
         }
      } else if !tokens().is_empty() {
         say_goodbye().await;
      }
      recheck_shown_members();
      sleep(NAP).await;
   }
}

fn badges_for(user_id: &str, member: bool) -> Vec<Badge> {
   let badge_vault = Options::load().badge_vault;
   let mut badges = STATE.with_borrow(|state| state.team.badges_of(user_id, member));
   let entries = storage::get(CACHE_KEY)
      .and_then(|list| Entries::parse(&format!("{{\"badges\":{}}}", entries_of(&list, user_id)?)))
      .map(|entries| entries.badges)
      .unwrap_or_default();
   for badge in parse_badges(&entries, badge_vault) {
      if badges.iter().all(|shown| shown.uri != badge.uri) {
         badges.push(badge);
      }
   }
   badges
}

enum UserRoute {
   Profile { id: String },
   Badges { id: String },
}

impl UserRoute {
   fn parse(path: &str) -> Option<Self> {
      let rest = path.strip_prefix("/users/")?;
      let (id, tail) = rest.split_once('/')?;
      let kind =
         if tail == "profile" || tail.starts_with("profile?") || tail.starts_with("profile#") {
            0
         } else if tail == "badges" || tail.starts_with("badges?") || tail.starts_with("badges#") {
            1
         } else {
            return None;
         };
      if id == "@me" {
         if kind == 1 {
            return None;
         }
         let id = current_user()?.to_string();
         return Some(Self::Profile { id });
      }
      if !id.chars().all(|ch| ch.is_ascii_digit()) {
         return None;
      }
      Some(if kind == 0 {
         Self::Profile { id: id.to_owned() }
      } else {
         Self::Badges { id: id.to_owned() }
      })
   }
}

fn sync_names(on: bool) {
   STATE.with_borrow_mut(|state| {
      for (slot, hook, place) in [
         (&mut state.author, Hook::Author, Decoration::AuthorName),
         (&mut state.names, Hook::Members, Decoration::MemberName),
      ] {
         if !on {
            *slot = None;
         } else if slot.is_none() {
            match decorate(hook.into(), place.name(), 0) {
               Ok(decorator) => *slot = Some(decorator),
               Err(err) => write(Level::Info, &format!("{} badges are off: {}", place.name(), err.name())),
            }
         }
      }
   });
}

fn redraw(user: Option<u64>) {
   STATE.with_borrow(|state| {
      for decorator in [&state.author, &state.names].into_iter().flatten() {
         decorator.invalidate(user);
      }
   });
}

fn known_member(state: &mut State, id: u64) -> bool {
   let key = id.to_string();
   let known = state.members.get(&key).copied();
   if known.is_none_or(|(_, until)| now() >= until) && !state.asking.contains(&id) {
      state.asking.push(id);
      if !state.fetching {
         state.fetching = true;
         defer(Hook::Ask.into(), 0);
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
      let at = now();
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
      let ids = batch.iter().map(u64::to_string).collect::<Vec<_>>().join(",");
      let found = velacord::plugin::http::fetch(HttpRequest {
         method:  HttpMethod::Get,
         url:     format!("{MEMBERS_API}?ids={ids}"),
         headers: vec![],
         body:    None,
      })
      .await
      .ok()
      .filter(|response| response.status == 200)
      .and_then(|response| Members::parse(&String::from_utf8_lossy(&response.body)))
      .map(|list| list.users.into_iter().map(|id| id.trim().to_owned()).collect::<HashSet<_>>());
      let changed = STATE.with_borrow_mut(|state| keep_answer(&mut state.members, &batch, found.as_ref(), now()));
      for id in changed {
         redraw(Some(id));
      }
   }
}

fn rank_of(state: &mut State, id: u64) -> Option<&'static str> {
   let worn = state.team.users.get(&id.to_string()).cloned().unwrap_or_default();
   if let Some(rank) = RANKS.iter().copied().find(|rank| worn.iter().any(|badge| badge.trim() == *rank)) {
      return Some(rank);
   }
   let me = current_user() == Some(id);
   let member = if me { Options::load().velacord_user } else { known_member(state, id) };
   member.then_some(MEMBER_BADGE)
}

fn name_glyph(state: &State, rank: &str) -> Glyph {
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
      .filter(|icon| allowed_art(icon));
   let label = badge.and_then(|badge| badge.label.as_deref()).unwrap_or("Velacord").trim();
   let tip = match badge.and_then(|badge| badge.description.as_deref()).map(str::trim) {
      Some(about) if !about.is_empty() => format!("{label} \u{2014} {about}"),
      _ => label.to_owned(),
   };
   Glyph {
      art:   GlyphArt::Svg(art.to_owned()),
      color: Some(color),
      uri:   icon.map(|icon| format!("{icon}{TIP_MARK}{tip}")),
   }
}

fn show_custom() -> bool {
   Options::load().show_custom
}

struct GlobalBadges;

#[velacord_sdk::plugin(settings: Options, tags: Hook, grants: [discord_write, http], description: "Shows the Velacord and community badges other people have. Your own badge is off until you turn it on", version: "0.8.8", author: "Velacord", warning: "Only if you turn on your own Velacord badge, tells velacord.dev your Discord ID so others can see it. To show badges it sends the IDs of people on your screen to velacord.dev, and downloads the list of community badges from an external badge service. The badge list, and a key that lets Velacord delete your ID again, are saved on this PC")]
impl Plugin for GlobalBadges {
   async fn init() -> Result<(), String> {
      read_saved();
      read_team_cache();
      storage::delete(MEMBERS_CACHE_KEY);
      let profile = intercept_responses(Hook::Profiles.into(), &Route {
         method:   Some(Method::Get),
         endpoint: Api::Profile.into(),
      });
      let badges = intercept_responses(Hook::Profiles.into(), &Route {
         method:   Some(Method::Get),
         endpoint: Api::Badges.into(),
      });
      STATE.with_borrow_mut(|state| state.hooks = Some((profile, badges)));
      sync_names(Options::load().next_to_names);
      defer(Hook::Fresh.into(), 0);
      Ok(())
   }

   fn render(_tag: Hook, id: u64) -> Option<Rendered> {
      let icon = STATE.with_borrow_mut(|state| {
         let rank = rank_of(state, id)?;
         Some(name_glyph(state, rank))
      })?;
      Some(Rendered {
         pieces: vec![Piece {
            text:  String::new(),
            color: None,
            icons: vec![icon],
         }],
         tint:   None,
      })
   }

   async fn deferred(tag: Hook, _id: u64) {
      match tag {
         Hook::Fresh => {
            if now() >= STATE.with_borrow(|state| state.team_refresh_at) {
               refresh_team().await;
            }
            if now() >= STATE.with_borrow(|state| state.refresh_at) {
               refresh_users().await;
            }
            keep_members_fresh().await;
         },
         Hook::Ask => ask_members().await,
         _ => {},
      }
   }

   async fn setting_changed(key: OptionsKey, options: Options) {
      match key {
         OptionsKey::NextToNames => sync_names(options.next_to_names),
         OptionsKey::VelacordUser => {
            redraw(current_user());
            if !options.velacord_user {
               say_goodbye().await;
            } else if let Some(me) = current_user() {
               say_hello(me.to_string()).await;
            }
         },
         _ => {},
      }
   }

   async fn discord_rewrite_response(
      _tag: Hook,
      request: DiscordRequest,
      status: u16,
      body: &Body,
   ) -> Option<Response> {
      let path = request.path.as_str();
      let route = UserRoute::parse(path)?;
      let text = body.text()?;
      match route {
         UserRoute::Profile { id } => {
            if !(200..300).contains(&status) {
               return None;
            }
            let mut data = Value::parse(&text)?;
            if data.kind() != velacord::plugin::json::Kind::Object {
               return None;
            }
            let member = is_member(&id).await;
            let extra = badges_for(&id, member);
            if extra.is_empty() {
               return None;
            }
            let injected = extra
               .iter()
               .map(|badge| {
                  ProfileBadge {
                     id:              badge.id().to_string(),
                     description:     badge.display_name(),
                     icon:            format!("phx_u_{}", to_hex(&badge.uri)),
                     simple_icon_url: badge.uri.clone(),
                  }
                  .to_json()
               })
               .collect::<Vec<_>>();
            Some(Response {
               status,
               body: injected_badges(&mut data, injected),
            })
         },
         UserRoute::Badges { id } => {
            let no_badges = status == 404;
            if !no_badges && !(200..300).contains(&status) {
               return None;
            }
            let member = is_member(&id).await;
            let extra = badges_for(&id, member);
            if extra.is_empty() {
               return None;
            }
            let mut data = if no_badges {
               Value::parse("{}")?
            } else {
               let data = Value::parse(&text)?;
               if data.kind() != velacord::plugin::json::Kind::Object {
                  return None;
               }
               data
            };
            let show_custom = show_custom();
            let injected = extra
               .iter()
               .map(|badge| {
                  BadgesEntry {
                     badge_id:                  badge.id(),
                     name:                      badge.display_name(),
                     description:               match (&badge.about, show_custom) {
                        (Some(about), _) => about.clone(),
                        (None, true) => format!("{} badge.", badge.label()),
                        (None, false) => String::new(),
                     },
                     rarity:                    5,
                     simple_icon_url:           badge.url(false),
                     simple_icon_raster_url:    badge.url(false),
                     complex_icon_static_url:   badge.url(false),
                     is_earnable:               true,
                     owned:                     true,
                     hidden:                    false,
                     info_label:                show_custom.then(|| badge.label().to_owned()),
                     complex_icon_animated_url: badge.animated().then(|| badge.url(true)),
                  }
                  .to_json()
               })
               .collect::<Vec<_>>();
            Some(Response {
               status: if no_badges { 200 } else { status },
               body:   injected_badges(&mut data, injected),
            })
         },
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
      MEMBERS_TTL,
      RETRY_DELAY,
      entries_of,
      has_users,
      keep_answer,
   };

   #[test]
   fn one_person_is_found_in_the_whole_list() {
      let new = r#"{"status":200,"totalUsers":2,"users":{"1":[{"tooltip":"a \"]\" b","mod":"x","badge":"u"},{"mod":"y"}],"12":[{"tooltip":"1","mod":"z"}],"3":[]}}"#;
      let old = r#"{"at":5,"users":{"12":[{"mod":"z","tooltip":"1"}],"1":[{"mod":"x","tooltip":"a \"]\" b"},{"mod":"y"}]}}"#;
      for list in [new, old] {
         assert!(has_users(list));
         let found = entries_of(list, "1").expect("the first person");
         assert!(found.starts_with(r#"[{""#) && found.ends_with(r#"{"mod":"y"}]"#), "{found}");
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
      let changed = keep_answer(&mut members, &[7, 8], Some(&HashSet::from(["7".to_owned()])), 200);
      assert_eq!(changed, vec![7]);
      assert_eq!(members["8"], (false, 200 + MEMBERS_TTL));
   }
}
