use std::{
   cell::RefCell,
   collections::{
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
   },
   json::Value,
   log::{
      Level,
      write,
   },
   stores::{
      Cell,
      sql,
   },
   ui::{
      Decorator,
      Piece,
      Rendered,
      current_place,
      decorate,
      place_moved,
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
const LOAD_RETRY_MS: u64 = 2_000;
const DISCORD_EMPLOYEE: u64 = 1;
const CACHE_LIMIT: usize = 20_000;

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
   asked:    u64,
   draining: bool,
   place:    Option<Spot>,
   author:   Option<Decorator>,
   members:  Option<Decorator>,
   hooks:    Vec<Subscription>,
   observer: Option<Interceptor>,
   watching: bool,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
   static WEBHOOKS_READ: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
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

async fn learn_cached_webhooks() {
   if WEBHOOKS_READ.replace(true) {
      return;
   }
   let found = sql(
      "SELECT DISTINCT CAST(json_extract(CAST(v AS TEXT), '$.author.id') AS TEXT) FROM messages \
       WHERE json_extract(CAST(v AS TEXT), '$.webhook_id') IS NOT NULL"
         .to_owned(),
      Vec::new(),
   )
   .await;
   match found {
      Ok(rows) => {
         STATE.with_borrow_mut(|state| {
            state.webhooks.extend(
               rows
                  .rows
                  .iter()
                  .filter_map(|row| text_of(row.first())?.parse::<u64>().ok()),
            );
         });
      },
      Err(err) => {
         WEBHOOKS_READ.set(false);
         write(Level::Info, &format!("webhooks in loaded messages can't be read: {err}"));
      },
   }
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

fn stale(state: &State) -> bool {
   state.asked == 0 || now().saturating_sub(state.asked) > LOAD_RETRY_MS
}

fn ask_load(state: &mut State) {
   if !state.draining || stale(state) {
      state.draining = true;
      state.asked = now().max(1);
      defer(Hook::Load.into(), 0);
   }
}

async fn drain() {
   loop {
      let batch = STATE.with_borrow_mut(|state| {
         let batch = std::mem::take(&mut state.pending);
         state.draining = !batch.is_empty();
         state.asked = if batch.is_empty() { 0 } else { now().max(1) };
         batch
      });
      if batch.is_empty() {
         return;
      }
      learn_cached_webhooks().await;
      for (spot, user) in batch {
         let facts = load(spot, user).await;
         STATE.with_borrow_mut(|state| {
            if state.facts.len() >= CACHE_LIMIT {
               state.facts.clear();
            }
            state.facts.insert((spot, user), facts);
            state.queued.remove(&(spot, user));
         });
         invalidate(Some(user));
      }
   }
}


struct MoreUserTags;

#[velacord_sdk::plugin(
   min_velacord: "2026.12.23.1200",
   grants: [gateway, discord_read],
   settings: Options,
   tags: Hook,
   description: "Shows Discord Staff, owner, admin, mod and webhook tags next to names in chat",
   version: "1.3.4",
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
      Ok(())
   }

   fn render(tag: Hook, id: u64) -> Option<Rendered> {
      let spot = here();
      let found = STATE.with_borrow_mut(|state| {
         let webhook = tag == Hook::Author && state.webhooks.contains(&id);
         let found = match state.facts.get(&(spot, id)) {
            Some(facts) => Some((*facts, webhook)),
            None => {
               if state.queued.insert((spot, id)) {
                  state.pending.push((spot, id));
                  ask_load(state);
               }
               webhook.then_some((None, true))
            },
         };
         found
      });
      let picked = with_options(|options| found.and_then(|(facts, webhook)| pick(facts, webhook, options)))?;
      Some(Rendered {
         pieces: vec![Piece {
            text:  picked.text().to_owned(),
            color: Some(picked.color()),
            icons: Vec::new(),
         }],
         tint:   None,
      })
   }

   async fn deferred(tag: Hook, _id: u64) {
      match tag {
         Hook::Load => drain().await,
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
               if STATE.with_borrow(|state| !state.pending.is_empty() && stale(state)) {
                  drain().await;
               }
               place_moved(WATCH_MS).await;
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
