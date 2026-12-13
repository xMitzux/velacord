use base64::{
   Engine,
   engine::general_purpose::STANDARD,
};
use std::{
   cell::RefCell,
   collections::{
      BTreeMap,
      HashMap,
      HashSet,
   },
};

use velacord::plugin::{
   discord::{
      Interceptor,
      Method,
      Request,
      Route,
      observe,
   },
   entities::Body,
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::{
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
   stores::{
      Cell,
      sql,
   },
   ui::{
      Decorator,
      Glyph,
      GlyphArt,
      Piece,
      Rendered,
      current_place,
      decorate,
   },
};
use velacord_sdk::{
   Api,
   Decoration,
   Event,
};

const ADMINISTRATOR: u64 = 1 << 3;
const KICK_MEMBERS: u64 = 1 << 1;
const BAN_MEMBERS: u64 = 1 << 2;
const MANAGE_CHANNELS: u64 = 1 << 4;
const MANAGE_GUILD: u64 = 1 << 5;
const MANAGE_MESSAGES: u64 = 1 << 13;
const MUTE_MEMBERS: u64 = 1 << 22;
const DEAFEN_MEMBERS: u64 = 1 << 23;
const MOVE_MEMBERS: u64 = 1 << 24;
const MANAGE_ROLES: u64 = 1 << 28;
const MODERATE_MEMBERS: u64 = 1 << 40;
const WATCH_MS: u32 = 500;
const DISCORD_EMPLOYEE: u64 = 1;
const CACHE_LIMIT: usize = 20_000;
const CROWN: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill-rule="evenodd" d="M6 2h12a4 4 0 0 1 4 4v12a4 4 0 0 1-4 4H6a4 4 0 0 1-4-4V6a4 4 0 0 1 4-4zM6.2 8.6l3 2.3L12 6.4l2.8 4.5 3-2.3-1.3 6.6H7.5zM7.6 16.4h8.8v1.6H7.6z"/></svg>"#;
const CODE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill-rule="evenodd" d="M6 2h12a4 4 0 0 1 4 4v12a4 4 0 0 1-4 4H6a4 4 0 0 1-4-4V6a4 4 0 0 1 4-4zM9.6 8.2l1.1 1.1L8 12l2.7 2.7-1.1 1.1L5.8 12zM14.4 8.2l3.8 3.8-3.8 3.8-1.1-1.1L16 12l-2.7-2.7z"/></svg>"#;
const SHIELD: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill-rule="evenodd" d="M6 2h12a4 4 0 0 1 4 4v12a4 4 0 0 1-4 4H6a4 4 0 0 1-4-4V6a4 4 0 0 1 4-4zM12 5.5l5 1.9v3.9c0 3.2-2.1 6-5 7-2.9-1-5-3.8-5-7V7.4z"/></svg>"#;
const TEAM_API: &str = "https://velacord.dev/badges.json";
const TEAM_CACHE_KEY: &str = "velacordbadges";
const TEAM_FORMAT: u32 = 1;
const TEAM_TTL_MS: u32 = 6 * 60 * 60 * 1000;
const TEAM_RETRY_MS: u32 = 30 * 60 * 1000;
const TIP_MARK: &str = "#velacord-tip=";
const ABOUT_MAX: usize = 200;

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(key = "inChat", title = "Show in chat", description = "Show the tags after names above messages.", default = true)]
   in_chat:      bool,
   #[setting(
      key = "inMemberList",
      title = "Show in the member list",
      description = "Show the tags after names in the member list.",
      default = true
   )]
   in_members:   bool,
   #[setting(
      key = "dontShowForBots",
      title = "Skip bots",
      description = "Don't put tags on bot accounts.",
      default = false
   )]
   skip_bots:    bool,
   #[setting(
      key = "discordStaff",
      title = "Discord Staff tag",
      description = "Tag people who work at Discord, everywhere including DMs.",
      default = false
   )]
   discord_staff: bool,
   #[setting(
      key = "velacordTeam",
      title = "Velacord team icon",
      description = "Show the Velacord badge next to the people who make Velacord.",
      default = true
   )]
   velacord_team: bool,
   #[setting(key = "webhook", title = "Webhook tag", description = "Tag messages sent by webhooks.", default = false)]
   webhook:      bool,
   #[setting(key = "owner", title = "Owner tag", description = "Tag the person who owns the server.", default = false)]
   owner:        bool,
   #[setting(
      key = "admin",
      title = "Admin tag",
      description = "Tag people with the administrator permission.",
      default = false
   )]
   admin:        bool,
   #[setting(
      key = "staff",
      title = "Staff tag",
      description = "Tag people who can manage the server, channels or roles.",
      default = false
   )]
   staff:        bool,
   #[setting(
      key = "mod",
      title = "Mod tag",
      description = "Tag people who can manage messages, kick or ban.",
      default = false
   )]
   moderator:    bool,
   #[setting(key = "vcMod", title = "VC mod tag", description = "Tag people who can manage voice chats.", default = false)]
   voice_mod:    bool,
   #[setting(key = "chatMod", title = "Chat mod tag", description = "Tag people who can time out others.", default = false)]
   chat_mod:     bool,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Author,
   Members,
   Load,
   Watch,
   Messages,
   MemberUpdate,
   MessagesGet,
   Team,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Badge {
   DiscordStaff,
   Webhook,
   Owner,
   Admin,
   Staff,
   Moderator,
   VoiceMod,
   ChatMod,
}

impl Badge {
   const fn text(self) -> &'static str {
      match self {
         Self::DiscordStaff => "DISCORD STAFF",
         Self::Webhook => "WEBHOOK",
         Self::Owner => "OWNER",
         Self::Admin => "ADMIN",
         Self::Staff => "STAFF",
         Self::Moderator => "MOD",
         Self::VoiceMod => "VC MOD",
         Self::ChatMod => "CHAT MOD",
      }
   }

   const fn color(self) -> u32 {
      match self {
         Self::DiscordStaff => 0xFF58_65F2,
         Self::Webhook => 0xFF94_9BA4,
         Self::Owner => 0xFFF0_B232,
         Self::Admin => 0xFFED_4245,
         Self::Staff => 0xFFEB_459E,
         Self::Moderator => 0xFF57_F287,
         Self::VoiceMod => 0xFF00_A8FC,
         Self::ChatMod => 0xFF9B_84EE,
      }
   }

   fn shown(self, options: &Options) -> bool {
      match self {
         Self::DiscordStaff => options.discord_staff,
         Self::Webhook => options.webhook,
         Self::Owner => options.owner,
         Self::Admin => options.admin,
         Self::Staff => options.staff,
         Self::Moderator => options.moderator,
         Self::VoiceMod => options.voice_mod,
         Self::ChatMod => options.chat_mod,
      }
   }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Crew {
   Team,
   Developer,
   Owner,
}

impl Crew {
   fn from_badge(id: &str) -> Option<Self> {
      match id.trim() {
         "owner" => Some(Self::Owner),
         "developer" => Some(Self::Developer),
         "team" => Some(Self::Team),
         _ => None,
      }
   }

   const fn key(self) -> &'static str {
      match self {
         Self::Owner => "owner",
         Self::Developer => "developer",
         Self::Team => "team",
      }
   }

   fn picture(self) -> String {
      let png: &[u8] = match self {
         Self::Owner => include_bytes!("asset/owner.png"),
         Self::Developer => include_bytes!("asset/developer.png"),
         Self::Team => include_bytes!("asset/team.png"),
      };
      format!("data:image/png;base64,{}", STANDARD.encode(png))
   }

   const fn label(self) -> &'static str {
      match self {
         Self::Owner => "Velacord Owner",
         Self::Developer => "Velacord Developer",
         Self::Team => "Velacord Team",
      }
   }

   const fn about(self) -> &'static str {
      match self {
         Self::Owner => "Created and runs Velacord.",
         Self::Developer => "Builds Velacord and its plugins.",
         Self::Team => "Part of the Velacord team.",
      }
   }

   fn glyph(self) -> Glyph {
      let uri = PICTURES.with_borrow_mut(|pictures| {
         pictures
            .entry(self)
            .or_insert_with(|| {
               let tip = STATE.with_borrow(|state| state.about.get(&self).cloned())
                  .unwrap_or_else(|| tip_of(self.label(), self.about()));
               format!("{}{TIP_MARK}{tip}", self.picture())
            })
            .clone()
      });
      Glyph {
         art:   GlyphArt::Svg(self.art().to_owned()),
         color: Some(self.color()),
         uri:   Some(uri),
      }
   }

   const fn art(self) -> &'static str {
      match self {
         Self::Owner => CROWN,
         Self::Developer => CODE,
         Self::Team => SHIELD,
      }
   }

   const fn color(self) -> u32 {
      match self {
         Self::Owner => 0xFFF6_C453,
         Self::Developer => 0xFFB7_9CFF,
         Self::Team => 0xFF6D_8DFF,
      }
   }
}

fn tip_of(label: &str, about: &str) -> String {
   let clean = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
   let (label, about) = (clean(label), clean(about));
   let tip = match (label.is_empty(), about.is_empty()) {
      (false, false) => format!("{label} \u{2014} {about}"),
      (false, true) => label,
      (true, _) => about,
   };
   tip.chars().take(ABOUT_MAX).collect()
}

#[derive(velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct TeamBadge {
   #[json(skip_if_none)]
   label:       Option<String>,
   #[json(skip_if_none)]
   description: Option<String>,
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
   fn readable(&self) -> bool {
      self.version == Some(TEAM_FORMAT)
   }

   fn about(&self) -> HashMap<Crew, String> {
      [Crew::Owner, Crew::Developer, Crew::Team]
         .into_iter()
         .filter_map(|crew| {
            let badge = self.badges.get(crew.key())?;
            let label = badge.label.as_deref().unwrap_or(crew.label());
            let about = badge.description.as_deref().unwrap_or(crew.about());
            let tip = tip_of(label, about);
            (!tip.is_empty()).then_some((crew, tip))
         })
         .collect()
   }

   fn crew(&self) -> HashMap<u64, Crew> {
      self.users
         .iter()
         .filter_map(|(id, badges)| {
            let rank = badges.iter().filter_map(|badge| Crew::from_badge(badge)).max()?;
            Some((id.trim().parse().ok()?, rank))
         })
         .collect()
   }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Spot {
   guild:   Option<u64>,
   channel: Option<u64>,
}

fn here() -> Spot {
   let place = current_place();
   Spot {
      guild:   place.guild,
      channel: place.channel,
   }
}

#[derive(Clone, Copy)]
struct Facts {
   owner: bool,
   perms: u64,
   bot:   bool,
   staff: bool,
}

#[derive(Default)]
struct State {
   facts:    HashMap<(Spot, u64), Option<Facts>>,
   webhooks: HashSet<u64>,
   pending:  Vec<(Spot, u64)>,
   queued:   HashSet<(Spot, u64)>,
   place:    Option<Spot>,
   author:   Option<Decorator>,
   members:  Option<Decorator>,
   hooks:    Vec<Subscription>,
   observer: Option<Interceptor>,
   watching: bool,
   crew:     HashMap<u64, Crew>,
   about:    HashMap<Crew, String>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
   static PICTURES: RefCell<HashMap<Crew, String>> = RefCell::default();
   static OPTIONS: RefCell<Option<Options>> = const { RefCell::new(None) };
}

fn with_options<T>(read: impl FnOnce(&Options) -> T) -> T {
   OPTIONS.with_borrow_mut(|cached| read(cached.get_or_insert_with(Options::load)))
}

fn invalidate(user: Option<u64>) {
   STATE.with_borrow(|state| {
      for decorator in [&state.author, &state.members].into_iter().flatten() {
         decorator.invalidate(user);
      }
   });
}

fn text_of(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Integer(number) => Some(number.to_string()),
      _ => None,
   }
}

async fn row(table: &str, key: String) -> Option<Value> {
   let rows = sql(format!("SELECT CAST(v AS TEXT) FROM {table} WHERE k = ? LIMIT 1"), vec![key])
      .await
      .ok()?;
   Value::parse(&text_of(rows.rows.first()?.first())?)
}

fn bits(value: Option<Value>) -> u64 {
   value
      .and_then(|value| value.text().and_then(|text| text.parse().ok()).or_else(|| value.unsigned()))
      .unwrap_or(0)
}

fn permissions(guild: &Value, member_roles: &[u64], user: u64, guild_id: u64, channel: Option<&Value>) -> u64 {
   let roles = guild.get("roles").map(|roles| roles.items()).unwrap_or_default();
   let mut perms = 0;
   for role in &roles {
      let Some(id) = role.get("id").and_then(|id| id.unsigned()) else {
         continue;
      };
      if id == guild_id || member_roles.contains(&id) {
         perms |= bits(role.get("permissions"));
      }
   }
   if perms & ADMINISTRATOR != 0 {
      return u64::MAX;
   }
   let Some(channel) = channel else {
      return perms;
   };
   let overwrites = channel.get("permission_overwrites").map(|list| list.items()).unwrap_or_default();
   let find = |id: u64| {
      overwrites
         .iter()
         .find(|overwrite| overwrite.get("id").and_then(|found| found.unsigned()) == Some(id))
         .map(|overwrite| (bits(overwrite.get("allow")), bits(overwrite.get("deny"))))
   };
   if let Some((allow, deny)) = find(guild_id) {
      perms = (perms & !deny) | allow;
   }
   let (mut allow, mut deny) = (0, 0);
   for role in member_roles {
      if let Some((role_allow, role_deny)) = find(*role) {
         allow |= role_allow;
         deny |= role_deny;
      }
   }
   perms = (perms & !deny) | allow;
   if let Some((user_allow, user_deny)) = find(user) {
      perms = (perms & !user_deny) | user_allow;
   }
   perms
}

async fn load(spot: Spot, user: u64) -> Option<Facts> {
   let account = row("users", format!("{user:020}")).await;
   let bot = account
      .as_ref()
      .and_then(|found| found.get("bot")?.boolean())
      .unwrap_or(false);
   let flags = account
      .as_ref()
      .map(|found| bits(found.get("public_flags")) | bits(found.get("flags")))
      .unwrap_or(0);
   let staff = flags & DISCORD_EMPLOYEE != 0;
   let Some(guild_id) = spot.guild else {
      return Some(Facts {
         owner: false,
         perms: 0,
         bot,
         staff,
      });
   };
   let Some(guild) = row("guilds", format!("{guild_id:020}")).await else {
      return Some(Facts {
         owner: false,
         perms: 0,
         bot,
         staff,
      });
   };
   let owner = guild
      .get("properties")
      .and_then(|properties| properties.get("owner_id"))
      .and_then(|id| id.unsigned())
      == Some(user);
   let member = row("members", format!("{guild_id:020}:{user:020}")).await;
   if member.is_none() && !owner {
      return Some(Facts {
         owner,
         perms: 0,
         bot,
         staff,
      });
   }
   let member_roles = member
      .and_then(|member| member.get("roles"))
      .map(|roles| roles.items().iter().filter_map(Value::unsigned).collect::<Vec<_>>())
      .unwrap_or_default();
   let channel = match spot.channel {
      Some(channel) => row("channels", format!("{guild_id:020}:{channel:020}")).await,
      None => None,
   };
   let perms = permissions(&guild, &member_roles, user, guild_id, channel.as_ref());
   Some(Facts {
      owner,
      perms,
      bot,
      staff,
   })
}

async fn webhook_in_cache(user: u64) -> bool {
   let Ok(rows) = sql(
      "SELECT 1 FROM messages WHERE CAST(json_extract(CAST(v AS TEXT), '$.author.id') AS TEXT) = ? \
       AND json_extract(CAST(v AS TEXT), '$.webhook_id') IS NOT NULL LIMIT 1"
         .to_owned(),
      vec![user.to_string()],
   )
   .await
   else {
      return false;
   };
   !rows.rows.is_empty()
}

fn pick(facts: Option<Facts>, webhook: bool, options: &Options) -> Option<Badge> {
   if webhook && Badge::Webhook.shown(options) {
      return Some(Badge::Webhook);
   }
   let facts = facts?;
   if facts.staff && Badge::DiscordStaff.shown(options) {
      return Some(Badge::DiscordStaff);
   }
   if facts.bot && options.skip_bots {
      return None;
   }
   if facts.owner {
      return Badge::Owner.shown(options).then_some(Badge::Owner);
   }
   let has = |mask: u64| facts.perms & mask != 0;
   [
      (Badge::Admin, ADMINISTRATOR),
      (Badge::Staff, MANAGE_GUILD | MANAGE_CHANNELS | MANAGE_ROLES),
      (Badge::Moderator, MANAGE_MESSAGES | KICK_MEMBERS | BAN_MEMBERS),
      (Badge::VoiceMod, MOVE_MEMBERS | MUTE_MEMBERS | DEAFEN_MEMBERS),
      (Badge::ChatMod, MODERATE_MEMBERS),
   ]
   .into_iter()
   .find(|(tag, mask)| has(*mask) && tag.shown(options))
   .map(|(tag, _)| tag)
}

fn learn_webhook(message: &Value) {
   if message.get("webhook_id").and_then(|id| id.unsigned()).is_none() {
      return;
   }
   let Some(author) = message.get("author").and_then(|author| author.get("id")?.unsigned()) else {
      return;
   };
   if STATE.with_borrow_mut(|state| state.webhooks.insert(author)) {
      invalidate(Some(author));
   }
}

fn read_team_cache() -> Option<u64> {
   let cached = TeamFile::parse(&storage::get(TEAM_CACHE_KEY)?).filter(TeamFile::readable)?;
   learn_team(&cached);
   Some(cached.at)
}

async fn refresh_team() -> bool {
   let response = velacord::plugin::http::fetch(HttpRequest {
      method:  HttpMethod::Get,
      url:     TEAM_API.to_owned(),
      headers: vec![],
      body:    None,
   })
   .await;
   let Ok(response) = response.inspect_err(|_| write(Level::Info, "Velacord badges are offline, using the saved list"))
   else {
      return false;
   };
   if response.status != 200 {
      write(Level::Info, &format!("Velacord badges answered {}, using the saved list", response.status));
      return false;
   }
   let Some(mut team) = TeamFile::parse(&String::from_utf8_lossy(&response.body)).filter(TeamFile::readable) else {
      write(Level::Warn, "Velacord badges came back in a format this version cannot read");
      return false;
   };
   team.at = now();
   if let Err(err) = storage::set(TEAM_CACHE_KEY, &team.to_json()) {
      write(Level::Warn, &format!("saving the Velacord badge cache: {}", err.name()));
   }
   learn_team(&team);
   true
}

fn learn_team(team: &TeamFile) {
   STATE.with_borrow_mut(|state| {
      state.crew = team.crew();
      state.about = team.about();
   });
   PICTURES.with_borrow_mut(HashMap::clear);
}

fn sync_decorators(options: &Options) {
   STATE.with_borrow_mut(|state| {
      for (slot, wanted, hook, place) in [
         (&mut state.author, options.in_chat, Hook::Author, Decoration::AuthorName),
         (&mut state.members, options.in_members, Hook::Members, Decoration::MemberName),
      ] {
         if !wanted {
            *slot = None;
         } else if slot.is_none() {
            match decorate(hook.into(), place.name(), 0) {
               Ok(decorator) => *slot = Some(decorator),
               Err(err) => write(Level::Info, &format!("{} tags are off: {}", place.name(), err.name())),
            }
         }
      }
   });
}

struct MoreUserTags;

#[velacord_sdk::plugin(
   grants: [gateway, discord_read, http],
   settings: Options,
   tags: Hook,
   description: "Shows Velacord team, Discord Staff, owner, admin, mod and webhook tags next to names in chat",
   version: "1.3.1",
   author: "Velacord",
)]
impl Plugin for MoreUserTags {
   async fn init() -> Result<(), String> {
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = Vec::new();
      for (hook, event) in [(Hook::Messages, Event::MessageCreate), (Hook::MemberUpdate, Event::GuildMemberUpdate)] {
         match subscribe(hook.into(), event.name(), all) {
            Ok(subscription) => hooks.push(subscription),
            Err(err) => write(Level::Info, &format!("{} is not tracked: {err:?}", event.name())),
         }
      }
      let observer = observe(Hook::MessagesGet.into(), &Route {
         method:   Some(Method::Get),
         endpoint: Api::Messages.into(),
      });
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.observer = Some(observer);
      });
      sync_decorators(&Options::load());
      defer(Hook::Watch.into(), 0);
      defer(Hook::Team.into(), 0);
      Ok(())
   }

   fn render(tag: Hook, id: u64) -> Option<Rendered> {
      let spot = STATE.with_borrow(|state| state.place).unwrap_or_else(here);
      let (found, crew) = STATE.with_borrow_mut(|state| {
         let webhook = tag == Hook::Author && state.webhooks.contains(&id);
         let crew = state.crew.get(&id).copied();
         let found = match state.facts.get(&(spot, id)) {
            Some(facts) => Some((*facts, webhook)),
            None => {
               if state.queued.insert((spot, id)) {
                  state.pending.push((spot, id));
                  defer(Hook::Load.into(), id);
               }
               webhook.then_some((None, true))
            },
         };
         (found, crew)
      });
      let (crew, picked) = with_options(|options| {
         (
            crew.filter(|_| options.velacord_team),
            found.and_then(|(facts, webhook)| pick(facts, webhook, options)),
         )
      });
      let pieces = crew
         .map(|crew| Piece {
            text:  String::new(),
            color: None,
            icons: vec![crew.glyph()],
         })
         .into_iter()
         .chain(picked.map(|picked| Piece {
            text:  picked.text().to_owned(),
            color: Some(picked.color()),
            icons: Vec::new(),
         }))
         .collect::<Vec<_>>();
      if pieces.is_empty() {
         return None;
      }
      Some(Rendered { pieces, tint: None })
   }

   async fn deferred(tag: Hook, _id: u64) {
      match tag {
         Hook::Load => {
            let batch = STATE.with_borrow_mut(|state| std::mem::take(&mut state.pending));
            for (spot, user) in batch {
               let facts = load(spot, user).await;
               let webhook = facts.is_none_or(|facts| facts.perms == 0 && !facts.owner)
                  && webhook_in_cache(user).await;
               STATE.with_borrow_mut(|state| {
                  if state.facts.len() >= CACHE_LIMIT {
                     state.facts.clear();
                  }
                  state.facts.insert((spot, user), facts);
                  state.queued.remove(&(spot, user));
                  if webhook {
                     state.webhooks.insert(user);
                  }
               });
               invalidate(Some(user));
            }
         },
         Hook::Team => {
            if let Some(saved_at) = read_team_cache() {
               invalidate(None);
               let fresh_for = (saved_at + u64::from(TEAM_TTL_MS)).saturating_sub(now());
               if fresh_for > 0 {
                  sleep(u32::try_from(fresh_for).unwrap_or(TEAM_TTL_MS)).await;
               }
            }
            loop {
               let wait = if refresh_team().await {
                  invalidate(None);
                  TEAM_TTL_MS
               } else {
                  TEAM_RETRY_MS
               };
               sleep(wait).await;
            }
         },
         Hook::Watch => {
            if STATE.with_borrow_mut(|state| std::mem::replace(&mut state.watching, true)) {
               return;
            }
            loop {
               let spot = here();
               let moved = STATE.with_borrow_mut(|state| {
                  let moved = state.place.is_some_and(|last| last != spot);
                  state.place = Some(spot);
                  moved
               });
               if moved {
                  invalidate(None);
               }
               sleep(WATCH_MS).await;
            }
         },
         _ => {},
      }
   }

   async fn gateway_event(tag: Hook, payload: &Payload) {
      match tag {
         Hook::Messages => learn_webhook(&payload.json()),
         Hook::MemberUpdate => {
            let json = payload.json();
            let Some(user) = json.get("user").and_then(|user| user.get("id")?.unsigned()) else {
               return;
            };
            STATE.with_borrow_mut(|state| state.facts.retain(|(_, cached), _| *cached != user));
            invalidate(Some(user));
         },
         _ => {},
      }
   }

   async fn discord_response(_tag: Hook, _request: Request, status: u16, body: &Body) {
      if !(200..300).contains(&status) {
         return;
      }
      let Some(list) = body.text().and_then(|text| Value::parse(&text)) else {
         return;
      };
      for message in list.items() {
         learn_webhook(&message);
      }
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      sync_decorators(&options);
      OPTIONS.set(Some(options));
      invalidate(None);
   }
}
