use std::{
   cell::RefCell,
   collections::{
      HashMap,
      HashSet,
   },
};

use velacord_sdk::{
   Tree,
   app,
   events::{
      self,
      Event,
      Heard,
      Listener,
      Only,
   },
   marks::{
      self,
      Drawing,
      Marker,
      Piece,
      Place,
   },
   past::{
      self,
      Cell,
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

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "inChat",
      title = "Show in chat",
      about = "Show the tags after names above messages.",
      usual = true
   )]
   in_chat:       bool,
   #[option(
      key = "inMemberList",
      title = "Show in the member list",
      about = "Show the tags after names in the member list.",
      usual = true
   )]
   in_members:    bool,
   #[option(
      key = "dontShowForBots",
      title = "Skip bots",
      about = "Don't put tags on bot accounts.",
      usual = false
   )]
   skip_bots:     bool,
   #[option(
      key = "discordStaff",
      title = "Discord Staff tag",
      about = "Tag people who work at Discord, everywhere including DMs.",
      usual = false
   )]
   discord_staff: bool,
   #[option(
      key = "webhook",
      title = "Webhook tag",
      about = "Tag messages sent by webhooks.",
      usual = false
   )]
   webhook:       bool,
   #[option(
      key = "owner",
      title = "Owner tag",
      about = "Tag the person who owns the server.",
      usual = false
   )]
   owner:         bool,
   #[option(
      key = "admin",
      title = "Admin tag",
      about = "Tag people with the administrator permission.",
      usual = false
   )]
   admin:         bool,
   #[option(
      key = "staff",
      title = "Staff tag",
      about = "Tag people who can manage the server, channels or roles.",
      usual = false
   )]
   staff:         bool,
   #[option(
      key = "mod",
      title = "Mod tag",
      about = "Tag people who can manage messages, kick or ban.",
      usual = false
   )]
   moderator:     bool,
   #[option(
      key = "vcMod",
      title = "VC mod tag",
      about = "Tag people who can manage voice chats.",
      usual = false
   )]
   voice_mod:     bool,
   #[option(
      key = "chatMod",
      title = "Chat mod tag",
      about = "Tag people who can time out others.",
      usual = false
   )]
   chat_mod:      bool,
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
   let place = screen::here();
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
   author:   Option<Marker>,
   members:  Option<Marker>,
   hooks:    Vec<Listener>,
   observer: Option<rest::Watch>,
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
         decorator.refresh(user);
      }
   });
}

fn text_of(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Bytes(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Whole(number) => Some(number.to_string()),
      _ => None,
   }
}

async fn row(table: &str, key: String) -> Option<Tree> {
   let rows = past::ask(
      format!("SELECT CAST(v AS TEXT) FROM {table} WHERE k = ? LIMIT 1"),
      vec![key],
   )
   .await
   .ok()?;
   Tree::parse(&text_of(rows.rows.first()?.first())?)
}

fn bits(value: Option<Tree>) -> u64 {
   value
      .and_then(|value| {
         value
            .as_text()
            .and_then(|text| text.parse().ok())
            .or_else(|| value.as_id())
      })
      .unwrap_or(0)
}

fn permissions(
   guild: &Tree,
   member_roles: &[u64],
   user: u64,
   guild_id: u64,
   channel: Option<&Tree>,
) -> u64 {
   let roles = guild.list("roles");
   let mut perms = 0;
   for role in &roles {
      let Some(id) = role.id("id") else {
         continue;
      };
      if id == guild_id || member_roles.contains(&id) {
         perms |= bits(role.at("permissions"));
      }
   }
   if perms & ADMINISTRATOR != 0 {
      return u64::MAX;
   }
   let Some(channel) = channel else {
      return perms;
   };
   let overwrites = channel.list("permission_overwrites");
   let find = |id: u64| {
      overwrites
         .iter()
         .find(|overwrite| overwrite.id("id") == Some(id))
         .map(|overwrite| (bits(overwrite.at("allow")), bits(overwrite.at("deny"))))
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
      .and_then(|found| found.truth("bot"))
      .unwrap_or(false);
   let flags = account
      .as_ref()
      .map(|found| bits(found.at("public_flags")) | bits(found.at("flags")))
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
   let owner = guild.id("properties/owner_id") == Some(user);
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
      .and_then(|member| member.at("roles"))
      .map(|roles| {
         roles
            .items()
            .iter()
            .filter_map(Tree::as_id)
            .collect::<Vec<_>>()
      })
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
   let found = past::ask(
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
         app::note(&format!("webhooks in loaded messages can't be read: {err}"));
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
      (
         Badge::Moderator,
         MANAGE_MESSAGES | KICK_MEMBERS | BAN_MEMBERS,
      ),
      (
         Badge::VoiceMod,
         MOVE_MEMBERS | MUTE_MEMBERS | DEAFEN_MEMBERS,
      ),
      (Badge::ChatMod, MODERATE_MEMBERS),
   ]
   .into_iter()
   .find(|(tag, mask)| has(*mask) && tag.shown(options))
   .map(|(tag, _)| tag)
}

fn learn_webhook(message: &Tree) {
   if message.id("webhook_id").is_none() {
      return;
   }
   let Some(author) = message.id("author/id") else {
      return;
   };
   if STATE.with_borrow_mut(|state| state.webhooks.insert(author)) {
      invalidate(Some(author));
   }
}

fn sync_decorators(options: &Options) {
   STATE.with_borrow_mut(|state| {
      for (slot, wanted, hook, place) in [
         (
            &mut state.author,
            options.in_chat,
            Hook::Author,
            Place::AuthorName,
         ),
         (
            &mut state.members,
            options.in_members,
            Hook::Members,
            Place::MemberName,
         ),
      ] {
         if !wanted {
            *slot = None;
         } else if slot.is_none() {
            match marks::add(hook, place, 0) {
               Ok(decorator) => *slot = Some(decorator),
               Err(err) => app::note(&format!("{} tags are off: {}", place.name(), err.name())),
            }
         }
      }
   });
}

fn stale(state: &State) -> bool {
   state.asked == 0 || app::clock().saturating_sub(state.asked) > LOAD_RETRY_MS
}

fn ask_load(state: &mut State) {
   if !state.draining || stale(state) {
      state.draining = true;
      state.asked = app::clock().max(1);
      app::later(Hook::Load, 0);
   }
}

async fn drain() {
   loop {
      let batch = STATE.with_borrow_mut(|state| {
         let batch = std::mem::take(&mut state.pending);
         state.draining = !batch.is_empty();
         state.asked = if batch.is_empty() {
            0
         } else {
            app::clock().max(1)
         };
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
   options: Options,
   tags: Hook,
   description: "Shows Discord Staff, owner, admin, mod and webhook tags next to names in chat",
   version: "1.3.4",
   author: "Velacord",
)]
impl Plugin for MoreUserTags {
   async fn start() -> Result<(), String> {
      let all = Only::ALL;
      let mut hooks = Vec::new();
      for (hook, event) in [
         (Hook::Messages, Event::MessageCreate),
         (Hook::MemberUpdate, Event::GuildMemberUpdate),
      ] {
         match events::listen(hook, event, all) {
            Ok(subscription) => hooks.push(subscription),
            Err(err) => app::note(&format!("{} is not tracked: {err:?}", event.name())),
         }
      }
      let observer = rest::follow(
         Hook::MessagesGet,
         &Route::to(Endpoint::Messages).only(Method::Get),
      );
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.observer = Some(observer);
      });
      sync_decorators(&Options::load());
      app::later(Hook::Watch, 0);
      Ok(())
   }

   fn draw(tag: Hook, id: u64) -> Option<Drawing> {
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
      let picked =
         with_options(|options| found.and_then(|(facts, webhook)| pick(facts, webhook, options)))?;
      Some(Drawing {
         pieces: vec![Piece {
            text:    picked.text().to_owned(),
            color:   Some(picked.color()),
            symbols: Vec::new(),
         }],
         wash:   None,
      })
   }

   async fn later(tag: Hook, _id: u64) {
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
               screen::moved(WATCH_MS).await;
            }
         },
         _ => {},
      }
   }

   async fn heard(tag: Hook, payload: &Heard) {
      match tag {
         Hook::Messages => learn_webhook(payload),
         Hook::MemberUpdate => {
            let json = payload;
            let Some(user) = json.id("user/id") else {
               return;
            };
            STATE.with_borrow_mut(|state| state.facts.retain(|(_, cached), _| *cached != user));
            invalidate(Some(user));
         },
         _ => {},
      }
   }

   async fn answered(_tag: Hook, _request: Request, status: u16, body: &Tree) {
      if !(200..300).contains(&status) {
         return;
      }
      for message in body.items() {
         learn_webhook(&message);
      }
   }

   async fn changed(_key: OptionsKey, options: Options) {
      sync_decorators(&options);
      OPTIONS.set(Some(options));
      invalidate(None);
   }
}
