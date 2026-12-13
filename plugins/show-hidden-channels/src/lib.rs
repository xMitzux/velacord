use std::{
   cell::RefCell,
   collections::HashMap,
};

use exports::velacord::plugin::rewrite_handler::Verdict;
use velacord::plugin::{
   gateway::{
      Filter,
      Payload,
      Subscription,
   },
   host::current_user,
   json::{
      Kind as JsonKind,
      Value,
   },
   log::{
      Level,
      write,
   },
   rewrite::{
      enqueue,
      intercept,
   },
   settings::request_restart,
   storage,
   stores::{
      Cell,
      sql,
   },
   ui::toast,
};
use velacord_sdk::Event;

const VIEW_CHANNEL: u64 = 1 << 10;
const ADMINISTRATOR: u64 = 1 << 3;
const MEMBER_OVERWRITE: u64 = 1;
const LOCK: &str = "🔒 ";
const ORIGINAL_PREFIX: &str = "original:";
const SHOWN_TYPES: [u64; 7] = [0, 2, 4, 5, 13, 15, 16];

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "showHidden",
      title = "Show hidden channels",
      description = "Turn this off before you turn the plugin off, so Discord hides those channels again",
      default = true
   )]
   show_hidden: bool,
   #[setting(
      key = "markLocked",
      title = "Mark hidden channels with a lock",
      description = "Puts a lock in front of the names of channels you can not open",
      default = true
   )]
   mark_locked: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Ready,
   Guild,
   Channel,
   Role,
   RoleDelete,
   Member,
}

#[derive(Default, Clone)]
struct GuildInfo {
   owner: Option<u64>,
   roles: HashMap<u64, u64>,
   mine:  Option<Vec<u64>>,
}

#[derive(Default)]
struct State {
   hooks:  Vec<Subscription>,
   guilds: HashMap<u64, GuildInfo>,
   me:     Option<u64>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::new(State::default());
}

fn id_of(value: Option<Value>) -> Option<u64> {
   value.and_then(|value| value.unsigned())
}

fn me() -> Option<u64> {
   STATE.with_borrow(|state| state.me).or_else(current_user)
}

fn items_of(value: &Value) -> Vec<Value> {
   match value.kind() {
      JsonKind::Array => value.items(),
      JsonKind::Object => value.entries().into_iter().map(|(_, value)| value).collect(),
      _ => Vec::new(),
   }
}

fn list(value: Option<Value>) -> Vec<Value> {
   value.as_ref().map(items_of).unwrap_or_default()
}

fn absorb_roles(info: &mut GuildInfo, roles: Vec<Value>) {
   for role in roles {
      if let (Some(id), Some(permissions)) = (id_of(role.get("id")), id_of(role.get("permissions"))) {
         info.roles.insert(id, permissions);
      }
   }
}

fn member_roles(member: &Value) -> Vec<u64> {
   list(member.get("roles")).iter().filter_map(|role| role.unsigned()).collect()
}

fn member_user(member: &Value) -> Option<u64> {
   id_of(member.get("user_id")).or_else(|| id_of(member.get("user").and_then(|user| user.get("id"))))
}

fn absorb_guild(guild: &Value, me: Option<u64>, extra_members: Vec<Value>) -> Option<u64> {
   let id = id_of(guild.get("id"))?;
   let owner = id_of(guild.get("properties").and_then(|properties| properties.get("owner_id")))
      .or_else(|| id_of(guild.get("owner_id")));
   let mut roles = list(guild.get("roles"));
   if let Some(partial) = guild.get("partial_updates") {
      roles.extend(list(partial.get("roles")));
   }
   let mut members = list(guild.get("members"));
   members.extend(extra_members);
   let mine = me.and_then(|me| members.iter().find(|member| member_user(member) == Some(me)).map(member_roles));
   STATE.with_borrow_mut(|state| {
      let info = state.guilds.entry(id).or_default();
      if owner.is_some() {
         info.owner = owner;
      }
      absorb_roles(info, roles);
      if mine.is_some() {
         info.mine = mine;
      }
   });
   Some(id)
}

fn can_view(guild: u64, me: u64, overwrites: &[Value]) -> Option<bool> {
   let info = STATE.with_borrow(|state| state.guilds.get(&guild).cloned())?;
   if info.owner == Some(me) {
      return Some(true);
   }
   let everyone = *info.roles.get(&guild)?;
   let mine = info.mine.as_ref()?;
   let mut permissions = everyone;
   for role in mine {
      permissions |= info.roles.get(role).copied().unwrap_or(0);
   }
   if permissions & ADMINISTRATOR != 0 {
      return Some(true);
   }
   let read = |overwrite: &Value| {
      (
         id_of(overwrite.get("id")).unwrap_or(0),
         overwrite.get("type").and_then(|kind| kind.unsigned()).unwrap_or(0),
         id_of(overwrite.get("allow")).unwrap_or(0),
         id_of(overwrite.get("deny")).unwrap_or(0),
      )
   };
   let parsed = overwrites.iter().map(read).collect::<Vec<_>>();
   if let Some((_, _, allow, deny)) = parsed.iter().find(|(id, kind, ..)| *id == guild && *kind != MEMBER_OVERWRITE) {
      permissions = (permissions & !deny) | allow;
   }
   let (mut allowed, mut denied) = (0, 0);
   for (id, kind, allow, deny) in &parsed {
      if *kind != MEMBER_OVERWRITE && *id != guild && mine.contains(id) {
         allowed |= allow;
         denied |= deny;
      }
   }
   permissions = (permissions & !denied) | allowed;
   if let Some((_, _, allow, deny)) = parsed.iter().find(|(id, kind, ..)| *id == me && *kind == MEMBER_OVERWRITE) {
      permissions = (permissions & !deny) | allow;
   }
   Some(permissions & VIEW_CHANNEL != 0)
}

fn opened_overwrites(overwrites: &[Value], me: u64) -> String {
   let mut parts = Vec::with_capacity(overwrites.len() + 1);
   let mut found = false;
   for overwrite in overwrites {
      let is_me = id_of(overwrite.get("id")) == Some(me)
         && overwrite.get("type").and_then(|kind| kind.unsigned()) == Some(MEMBER_OVERWRITE);
      if !is_me {
         parts.push(overwrite.to_text());
         continue;
      }
      found = true;
      let allow = id_of(overwrite.get("allow")).unwrap_or(0) | VIEW_CHANNEL;
      let deny = id_of(overwrite.get("deny")).unwrap_or(0) & !VIEW_CHANNEL;
      parts.push(format!("{{\"id\":\"{me}\",\"type\":1,\"allow\":\"{allow}\",\"deny\":\"{deny}\"}}"));
   }
   if !found {
      parts.push(format!("{{\"id\":\"{me}\",\"type\":1,\"allow\":\"{VIEW_CHANNEL}\",\"deny\":\"0\"}}"));
   }
   format!("[{}]", parts.join(","))
}

fn quoted(text: &str) -> String {
   let mut out = String::with_capacity(text.len() + 2);
   out.push('"');
   for char in text.chars() {
      match char {
         '"' => out.push_str("\\\""),
         '\\' => out.push_str("\\\\"),
         '\n' => out.push_str("\\n"),
         control if u32::from(control) < 0x20 => out.push_str(&format!("\\u{:04x}", u32::from(control))),
         other => out.push(other),
      }
   }
   out.push('"');
   out
}

fn remember_original(channel: u64, guild: u64, original: &str) {
   let Some(saved) = Value::parse(original) else {
      return;
   };
   saved.set("guild_id", &quoted(&guild.to_string()));
   if storage::set(&format!("{ORIGINAL_PREFIX}{channel}"), &saved.to_text()).is_err() {
      write(Level::Warn, "show-hidden-channels: could not keep a channel's original data");
   }
}

fn open_channel(channel: &Value, guild: u64, me: u64, options: &Options) {
   let kind = channel.get("type").and_then(|kind| kind.unsigned()).unwrap_or(0);
   if !SHOWN_TYPES.contains(&kind) {
      return;
   }
   let Some(id) = id_of(channel.get("id")) else {
      return;
   };
   let overwrites = list(channel.get("permission_overwrites"));
   match can_view(guild, me, &overwrites) {
      Some(false) => {},
      Some(true) => {
         storage::delete(&format!("{ORIGINAL_PREFIX}{id}"));
         return;
      },
      None => return,
   }
   remember_original(id, guild, &channel.to_text());
   channel.set("permission_overwrites", &opened_overwrites(&overwrites, me));
   if options.mark_locked {
      let name = channel.get("name").and_then(|name| name.text()).unwrap_or_default();
      if !name.starts_with(LOCK) {
         channel.set("name", &quoted(&format!("{LOCK}{name}")));
      }
   }
}

fn open_guild_channels(guild: &Value, id: u64, me: u64, options: &Options) {
   let mut channels = list(guild.get("channels"));
   if let Some(partial) = guild.get("partial_updates") {
      channels.extend(list(partial.get("channels")));
   }
   for channel in &channels {
      open_channel(channel, id, me, options);
   }
}

fn on_ready(ready: &Value, options: &Options) {
   let me = id_of(ready.get("user").and_then(|user| user.get("id"))).or_else(me);
   STATE.with_borrow_mut(|state| state.me = me);
   let Some(me) = me else {
      return;
   };
   let merged = list(ready.get("merged_members"));
   for (index, guild) in list(ready.get("guilds")).iter().enumerate() {
      let extra = merged.get(index).map(items_of).unwrap_or_default();
      if let Some(id) = absorb_guild(guild, Some(me), extra) {
         open_guild_channels(guild, id, me, options);
      }
   }
}

async fn seed_from_cache() {
   let Some(me) = me() else {
      return;
   };
   let text = |cell: &Cell| {
      match cell {
         Cell::Text(text) => Some(text.clone()),
         Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
         _ => None,
      }
   };
   if let Ok(rows) = sql("SELECT CAST(v AS TEXT) FROM guilds".to_owned(), Vec::new()).await {
      for row in &rows.rows {
         if let Some(guild) = row.first().and_then(text).and_then(|json| Value::parse(&json)) {
            absorb_guild(&guild, None, Vec::new());
         }
      }
   }
   let mine = sql(
      "SELECT k, CAST(v AS TEXT) FROM members WHERE k LIKE ?".to_owned(),
      vec![format!("%:{me:020}")],
   )
   .await;
   if let Ok(rows) = mine {
      for row in &rows.rows {
         let guild = row
            .first()
            .and_then(text)
            .and_then(|key| key.split(':').next().map(|part| part.trim_start_matches('0').to_owned()))
            .and_then(|digits| digits.parse::<u64>().ok());
         let member = row.get(1).and_then(text).and_then(|json| Value::parse(&json));
         if let (Some(guild), Some(member)) = (guild, member) {
            let roles = member_roles(&member);
            STATE.with_borrow_mut(|state| {
               let info = state.guilds.entry(guild).or_default();
               if info.mine.is_none() {
                  info.mine = Some(roles);
               }
            });
         }
      }
   }
}

fn restore_all() -> usize {
   let mut restored = 0;
   for key in storage::keys().into_iter().filter(|key| key.starts_with(ORIGINAL_PREFIX)) {
      if let Some(json) = storage::get(&key) {
         if enqueue(Event::ChannelUpdate.name(), &json).is_ok() {
            restored += 1;
         }
      }
      storage::delete(&key);
   }
   restored
}

struct ShowHiddenChannels;

#[velacord_sdk::plugin(
   tags: Hook,
   settings: Options,
   grants: [rewrite],
   description: "Shows the channels a server hides from you, marked with a lock, so you know they exist",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for ShowHiddenChannels {
   async fn init() -> Result<(), String> {
      STATE.with_borrow_mut(|state| state.me = current_user());
      let all = || {
         Filter {
            channel: None,
            guild:   None,
            author:  None,
         }
      };
      let mut hooks = vec![
         intercept(Hook::Ready.into(), Event::Ready.name(), all()).map_err(|err| err.name().to_owned())?,
         intercept(Hook::Guild.into(), Event::GuildCreate.name(), all()).map_err(|err| err.name().to_owned())?,
         intercept(Hook::Channel.into(), Event::ChannelCreate.name(), all()).map_err(|err| err.name().to_owned())?,
         intercept(Hook::Channel.into(), Event::ChannelUpdate.name(), all()).map_err(|err| err.name().to_owned())?,
      ];
      hooks.extend(
         [
            (Hook::Role, "GUILD_ROLE_CREATE"),
            (Hook::Role, "GUILD_ROLE_UPDATE"),
            (Hook::RoleDelete, "GUILD_ROLE_DELETE"),
            (Hook::Member, Event::GuildMemberUpdate.name()),
         ]
         .into_iter()
         .filter_map(|(tag, event)| intercept(tag.into(), event, all()).ok()),
      );
      STATE.with_borrow_mut(|state| state.hooks = hooks);
      seed_from_cache().await;
      Ok(())
   }

   fn rewrite(tag: Hook, payload: &Payload) -> Verdict {
      let options = Options::load();
      let json = payload.json();
      match tag {
         Hook::Ready => {
            if options.show_hidden {
               on_ready(&json, &options);
            }
         },
         Hook::Guild => {
            let me = me();
            if let Some(id) = absorb_guild(&json, me, Vec::new())
               && options.show_hidden
               && let Some(me) = me
            {
               open_guild_channels(&json, id, me, &options);
            }
         },
         Hook::Channel => {
            if let (true, Some(guild), Some(me)) = (options.show_hidden, id_of(json.get("guild_id")), me()) {
               open_channel(&json, guild, me, &options);
            }
         },
         Hook::Role => {
            if let (Some(guild), Some(role)) = (id_of(json.get("guild_id")), json.get("role")) {
               STATE.with_borrow_mut(|state| {
                  absorb_roles(state.guilds.entry(guild).or_default(), vec![role]);
               });
            }
         },
         Hook::RoleDelete => {
            if let (Some(guild), Some(role)) = (id_of(json.get("guild_id")), id_of(json.get("role_id"))) {
               STATE.with_borrow_mut(|state| {
                  if let Some(info) = state.guilds.get_mut(&guild) {
                     info.roles.remove(&role);
                  }
               });
            }
         },
         Hook::Member => {
            let guild = id_of(json.get("guild_id"));
            if let (Some(guild), Some(me)) = (guild, me())
               && member_user(&json) == Some(me)
            {
               let roles = member_roles(&json);
               STATE.with_borrow_mut(|state| state.guilds.entry(guild).or_default().mine = Some(roles));
            }
         },
      }
      Verdict::Keep
   }

   async fn setting_changed(key: OptionsKey, options: Options) {
      match key {
         OptionsKey::ShowHidden if options.show_hidden => {
            request_restart();
            toast("Restart Discord to show hidden channels again");
         },
         OptionsKey::ShowHidden => {
            let restored = restore_all();
            if restored == 0 {
               toast("Hidden channels are hidden again");
            } else if restored == 1 {
               toast("1 hidden channel is hidden again");
            } else {
               toast(&format!("{restored} hidden channels are hidden again"));
            }
         },
         OptionsKey::MarkLocked => {
            request_restart();
            toast("Restart Discord to update the channel names");
         },
      }
   }
}
