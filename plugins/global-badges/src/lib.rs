use std::{
   cell::RefCell,
   collections::{
      BTreeMap,
      BTreeSet,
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
};
use velacord_sdk::Api;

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
      description = "Let other Velacord users see that you use Velacord",
      default = true
   )]
   velacord_user: bool,
}

const API: &str = "https://badges.equicord.org/users";
const TTL: u64 = 6 * 60 * 60 * 1000;
const RETRY_DELAY: u64 = 30 * 1000;
const BADGE_ID_BASE: u64 = 900_000;
const CACHE_KEY: &str = "equibadges";
const TEAM_API: &str = "https://velacord.dev/badges.json";
const TEAM_CACHE_KEY: &str = "velacordbadges";
const TEAM_FORMAT: u32 = 1;
const TEAM_SOURCE: &str = "Velacord";
const MEMBERS_API: &str = "https://velacord.dev/api/users";
const HELLO_API: &str = "https://velacord.dev/api/hello";
const MEMBERS_CACHE_KEY: &str = "velacordusers";
const HELLO_KEY: &str = "velacordhello";
const MEMBER_BADGE: &str = "user";
const MEMBERS_TTL: u64 = 30 * 60 * 1000;
const HELLO_TTL: u64 = 12 * 60 * 60 * 1000;
const SIGN_IN_WAIT: u32 = 5_000;
const NAP: u32 = 60_000;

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

#[derive(velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct BadgeEntry {
   #[json(rename = "mod", skip_if_none)]
   mod_name: Option<String>,
   #[json(skip_if_none)]
   badge:    Option<String>,
   #[json(skip_if_none)]
   tooltip:  Option<String>,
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
struct Cache {
   at:    u64,
   users: BTreeMap<String, Vec<BadgeEntry>>,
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
   id: String,
}

#[derive(velacord_sdk::FromJson)]
struct ApiResponse {
   users: BTreeMap<String, Vec<BadgeEntry>>,
}

struct State {
   users:           BTreeMap<String, Vec<BadgeEntry>>,
   refresh_at:      u64,
   team:            TeamFile,
   team_refresh_at: u64,
   hooks:           Option<(Interceptor, Interceptor)>,
   members:         BTreeSet<String>,
}

type Interceptor = velacord::plugin::discord::Interceptor;

thread_local! {
   static STATE: RefCell<State> = const { RefCell::new(State {
      users:           BTreeMap::new(),
      refresh_at:      0,
      team:            TeamFile::empty(),
      team_refresh_at: 0,
      hooks:           None,
      members:         BTreeSet::new(),
   }) };
}

fn read_cache() {
   let Some(json) = storage::get(CACHE_KEY) else {
      return;
   };
   let Some(cached) = Cache::parse(&json) else {
      return;
   };
   if cached.users.is_empty() {
      return;
   }
   STATE.with_borrow_mut(|state| {
      state.users = cached.users;
      state.refresh_at = cached.at + TTL;
   });
}

async fn refresh_users() {
   let response = velacord::plugin::http::fetch(HttpRequest {
      method:  HttpMethod::Get,
      url:     API.to_owned(),
      headers: vec![],
      body:    None,
   })
   .await;
   let Ok(response) = response else {
      STATE.with_borrow_mut(|state| state.refresh_at = now() + RETRY_DELAY);
      return;
   };
   if response.status != 200 {
      STATE.with_borrow_mut(|state| state.refresh_at = now() + RETRY_DELAY);
      return;
   }
   let body = String::from_utf8_lossy(&response.body);
   let Some(body) = ApiResponse::parse(&body) else {
      STATE.with_borrow_mut(|state| state.refresh_at = now() + RETRY_DELAY);
      return;
   };
   if body.users.is_empty() {
      STATE.with_borrow_mut(|state| state.refresh_at = now() + RETRY_DELAY);
      return;
   }
   let cache = Cache {
      at:    now(),
      users: body.users,
   };
   let saved = cache.to_json();
   if let Err(err) = storage::set(CACHE_KEY, &saved) {
      write(
         Level::Warn,
         &format!("saving the badge cache: {}", err.name()),
      );
   }
   STATE.with_borrow_mut(|state| {
      state.users = cache.users;
      state.refresh_at = now() + TTL;
   });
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
}

fn is_member(user_id: &str) -> bool {
   let me = current_user().is_some_and(|me| me.to_string() == user_id);
   (me && Options::load().velacord_user)
      || STATE.with_borrow(|state| state.members.contains(user_id))
}

fn read_members_cache() {
   let Some(cached) = storage::get(MEMBERS_CACHE_KEY).and_then(|json| Members::parse(&json)) else {
      return;
   };
   STATE.with_borrow_mut(|state| state.members = cached.users.into_iter().collect());
}

async fn refresh_members() -> bool {
   let Ok(response) = velacord::plugin::http::fetch(HttpRequest {
      method:  HttpMethod::Get,
      url:     MEMBERS_API.to_owned(),
      headers: vec![],
      body:    None,
   })
   .await
   else {
      return false;
   };
   if response.status != 200 {
      return false;
   }
   let Some(list) = Members::parse(&String::from_utf8_lossy(&response.body)) else {
      return false;
   };
   let saved = Members {
      at:    now(),
      users: list.users,
   };
   let _ = storage::set(MEMBERS_CACHE_KEY, &saved.to_json());
   STATE.with_borrow_mut(|state| state.members = saved.users.into_iter().collect());
   true
}

async fn say_hello(id: String) {
   let last = storage::get(HELLO_KEY).and_then(|text| {
      text.split_once(':')
         .map(|(who, at)| (who.to_owned(), at.parse::<u64>().unwrap_or(0)))
   });
   if last.as_ref().is_some_and(|(who, at)| *who == id && now() < at + HELLO_TTL) {
      return;
   }
   let sent = velacord::plugin::http::fetch(HttpRequest {
      method:  HttpMethod::Post,
      url:     HELLO_API.to_owned(),
      headers: vec![("content-type".to_owned(), "application/json".to_owned())],
      body:    Some(Hello { id: id.clone() }.to_json().into_bytes()),
   })
   .await;
   if sent.is_ok_and(|response| response.status == 200) {
      let _ = storage::set(HELLO_KEY, &format!("{id}:{}", now()));
   }
}

async fn keep_members_fresh() {
   let mut next = 0;
   loop {
      if Options::load().velacord_user {
         if let Some(me) = current_user() {
            say_hello(me.to_string()).await;
         } else {
            sleep(SIGN_IN_WAIT).await;
            continue;
         }
      }
      if now() >= next {
         next = now() + if refresh_members().await { MEMBERS_TTL } else { RETRY_DELAY };
      }
      sleep(NAP).await;
   }
}

fn badges_for(user_id: &str) -> Vec<Badge> {
   let badge_vault = Options::load().badge_vault;
   let member = is_member(user_id);
   STATE.with_borrow(|state| {
      let mut badges = state.team.badges_of(user_id, member);
      if let Some(entries) = state.users.get(user_id) {
         for badge in parse_badges(entries, badge_vault) {
            if badges.iter().all(|shown| shown.uri != badge.uri) {
               badges.push(badge);
            }
         }
      }
      badges
   })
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

fn show_custom() -> bool {
   Options::load().show_custom
}

struct GlobalBadges;

#[velacord_sdk::plugin(settings: Options, grants: [discord_write, http], description: "Shows Velacord badges for everyone who uses Velacord, plus community badges", version: "0.7.0", author: "Velacord", warning: "Tells velacord.dev your Discord ID so other Velacord users see your badge (you can turn that off), and fetches community badges from an external badge service")]
impl Plugin for GlobalBadges {
   async fn init() -> Result<(), String> {
      read_cache();
      read_team_cache();
      read_members_cache();
      if now() >= STATE.with_borrow(|state| state.team_refresh_at) {
         refresh_team().await;
      }
      if now() >= STATE.with_borrow(|state| state.refresh_at) {
         refresh_users().await;
      }
      let profile = intercept_responses(0, &Route {
         method:   Some(Method::Get),
         endpoint: Api::Profile.into(),
      });
      let badges = intercept_responses(0, &Route {
         method:   Some(Method::Get),
         endpoint: Api::Badges.into(),
      });
      STATE.with_borrow_mut(|state| state.hooks = Some((profile, badges)));
      defer(0, 0);
      Ok(())
   }

   async fn deferred(_tag: u32, _id: u64) {
      keep_members_fresh().await;
   }

   async fn discord_rewrite_response(
      _tag: u32,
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
            let extra = badges_for(&id);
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
            let extra = badges_for(&id);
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
