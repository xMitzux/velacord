use std::{
   cell::RefCell,
   collections::BTreeSet,
};

use exports::velacord::plugin::gateway_send_handler::Verdict as SendVerdict;
use velacord::plugin::{
   discord_write::command,
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   gateway_send::{
      SendHook,
      intercept as intercept_sends,
   },
   host::current_user,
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
   types::Icon,
   ui::{
      Action,
      Choice,
      MenuAction,
      MenuTarget,
      PictureShape,
      add_menu_action,
      current_place,
      notify,
      notify_picture,
      toast,
   },
};
use velacord_sdk::{
   Event,
   SendOp,
};

const SILENT_FLAG: u64 = 1 << 12;
const SNIPPET_CHARS: usize = 160;

#[derive(Clone, Copy, Default, PartialEq, Eq, velacord_sdk::Choice)]
enum Status {
   #[default]
   #[choice(value = "dnd", label = "Do not disturb")]
   Dnd,
   #[choice(value = "idle", label = "Idle")]
   Idle,
   #[choice(value = "online", label = "Online")]
   Online,
   #[choice(value = "invisible", label = "Invisible")]
   Invisible,
}

impl Status {
   const fn name(self) -> &'static str {
      match self {
         Self::Dnd => "dnd",
         Self::Idle => "idle",
         Self::Online => "online",
         Self::Invisible => "invisible",
      }
   }
}

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "statusToUse",
      title = "Works while my status is",
      description = "Alerts from the people and places below only come through while you have this status",
      default = Status::Dnd
   )]
   status:             Status,
   #[setting(
      key = "users",
      title = "People",
      description = "Their DMs always come through",
      default = "",
      ids = "users"
   )]
   users:              String,
   #[setting(
      key = "channels",
      title = "Channels",
      description = "Mentions of you in these channels come through",
      default = "",
      ids = "channels"
   )]
   channels:           String,
   #[setting(
      key = "guilds",
      title = "Servers",
      description = "Mentions of you anywhere in these servers come through",
      default = "",
      ids = "servers"
   )]
   guilds:             String,
   #[setting(
      key = "allowOutsideOfDms",
      title = "People also outside DMs",
      description = "Let the people above through when they mention you in a server too",
      default = false
   )]
   allow_outside_dms:  bool,
   #[setting(
      key = "respectSilentPings",
      title = "Respect silent messages",
      description = "Skip messages sent with @silent",
      default = true
   )]
   respect_silent:     bool,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Created,
   Sessions,
   Ready,
   Presence,
   UserMenu,
   ChannelMenu,
   GuildMenu,
}

#[derive(Default)]
struct State {
   status:  Option<String>,
   users:   BTreeSet<u64>,
   channels: BTreeSet<u64>,
   guilds:  BTreeSet<u64>,
   hooks:   Vec<Subscription>,
   send:    Option<SendHook>,
   menus:   Vec<Action>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn ids_in(text: &str) -> BTreeSet<u64> {
   text
      .split(|letter: char| letter == ',' || letter.is_whitespace())
      .filter_map(|part| part.trim().parse::<u64>().ok())
      .collect()
}

fn storage_key(target: MenuTarget) -> &'static str {
   match target {
      MenuTarget::User => "users",
      MenuTarget::Channel => "channels",
      MenuTarget::Guild => "guilds",
   }
}

fn load_list(target: MenuTarget) -> BTreeSet<u64> {
   storage::get(storage_key(target))
      .and_then(|text| Value::parse(&text))
      .map(|list| list.items().iter().filter_map(Value::unsigned).collect())
      .unwrap_or_default()
}

fn save_list(target: MenuTarget, ids: &BTreeSet<u64>) {
   let list = ids.iter().map(|id| format!("\"{id}\"")).collect::<Vec<_>>().join(",");
   if let Err(err) = storage::set(storage_key(target), &format!("[{list}]")) {
      write(Level::Warn, &format!("saving the bypass list: {err:?}"));
   }
}

fn picked(target: MenuTarget, id: u64) -> bool {
   STATE.with_borrow(|state| {
      match target {
         MenuTarget::User => state.users.contains(&id),
         MenuTarget::Channel => state.channels.contains(&id),
         MenuTarget::Guild => state.guilds.contains(&id),
      }
   })
}

fn in_settings(target: MenuTarget, id: u64) -> bool {
   let options = Options::load();
   let text = match target {
      MenuTarget::User => options.users,
      MenuTarget::Channel => options.channels,
      MenuTarget::Guild => options.guilds,
   };
   ids_in(&text).contains(&id)
}

fn bypassed(target: MenuTarget, id: Option<u64>) -> bool {
   id.is_some_and(|id| picked(target, id) || in_settings(target, id))
}

fn status_from(value: &Value) -> Option<String> {
   value
      .get("status")
      .and_then(|status| status.text())
      .filter(|status| ["online", "idle", "dnd", "invisible"].contains(&status.as_str()))
}

fn set_status(status: Option<String>) {
   if let Some(status) = status {
      STATE.with_borrow_mut(|state| state.status = Some(status));
   }
}

async fn read_status() {
   let Ok(settings) = command("get_settings".to_owned(), "{}".to_owned()).await else {
      return;
   };
   let found = Value::parse(&settings).and_then(|value| {
      status_from(&value).or_else(|| value.get("ok").and_then(|ok| status_from(&ok)))
   });
   set_status(found);
}

fn sessions_status(value: &Value) -> Option<String> {
   let sessions = value.items();
   sessions
      .iter()
      .find(|session| session.get("session_id").and_then(|id| id.text()).as_deref() == Some("all"))
      .or_else(|| sessions.first())
      .and_then(status_from)
}

fn text_of(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
      _ => None,
   }
}

async fn lookup(query: &str, key: String) -> Option<String> {
   let rows = sql(query.to_owned(), vec![key]).await.ok()?;
   text_of(rows.rows.first()?.first()).filter(|text| !text.is_empty())
}

async fn my_roles(guild: u64, me: u64) -> BTreeSet<u64> {
   lookup(
      "SELECT CAST(v AS TEXT) FROM members WHERE k = ? LIMIT 1",
      format!("{guild:020}:{me:020}"),
   )
   .await
   .and_then(|text| Value::parse(&text))
   .and_then(|member| member.get("roles"))
   .map(|roles| roles.items().iter().filter_map(Value::unsigned).collect())
   .unwrap_or_default()
}

async fn mentions_me(json: &Value, me: u64, guild: Option<u64>) -> bool {
   let direct = json
      .get("mentions")
      .map(|list| list.items())
      .unwrap_or_default()
      .iter()
      .any(|user| user.get("id").and_then(|id| id.unsigned()) == Some(me));
   if direct {
      return true;
   }
   if json.get("mention_everyone").and_then(|flag| flag.boolean()) == Some(true) {
      return true;
   }
   let roles = json
      .get("mention_roles")
      .map(|list| list.items().iter().filter_map(Value::unsigned).collect::<Vec<_>>())
      .unwrap_or_default();
   match guild {
      Some(guild) if !roles.is_empty() => {
         let mine = my_roles(guild, me).await;
         roles.iter().any(|role| mine.contains(role))
      },
      _ => false,
   }
}

fn snippet(content: &str) -> String {
   let flat = content.split_whitespace().collect::<Vec<_>>().join(" ");
   if flat.chars().count() <= SNIPPET_CHARS {
      return flat;
   }
   let cut = flat.chars().take(SNIPPET_CHARS).collect::<String>();
   format!("{}…", cut.trim_end())
}

async fn place_label(channel: Option<u64>, guild: Option<u64>) -> Option<String> {
   let guild = guild?;
   let channel_name = match channel {
      Some(channel) => {
         lookup(
            "SELECT json_extract(CAST(v AS TEXT), '$.name') FROM channels WHERE k LIKE ? LIMIT 1",
            format!("%:{channel:020}"),
         )
         .await
      },
      None => None,
   };
   let guild_name = lookup(
      "SELECT json_extract(CAST(v AS TEXT), '$.properties.name') FROM guilds WHERE k = ? LIMIT 1",
      format!("{guild:020}"),
   )
   .await;
   match (channel_name, guild_name) {
      (Some(channel), Some(guild)) => Some(format!("#{channel}, {guild}")),
      (Some(channel), None) => Some(format!("#{channel}")),
      (None, Some(guild)) => Some(guild),
      (None, None) => None,
   }
}

async fn handle(payload: &Payload) {
   let Some(me) = current_user() else {
      return;
   };
   let options = Options::load();
   let wanted = options.status.name();
   if STATE.with_borrow(|state| state.status.as_deref() != Some(wanted)) {
      return;
   }
   let json = payload.json();
   let Some(author) = json.get("author") else {
      return;
   };
   let author_id = author.get("id").and_then(|id| id.unsigned());
   let content = payload.content().unwrap_or_default();
   if author_id == Some(me) || content.trim().is_empty() {
      return;
   }
   let flags = json.get("flags").and_then(|flags| flags.unsigned()).unwrap_or(0);
   if options.respect_silent && flags & SILENT_FLAG != 0 {
      return;
   }
   let channel = payload.channel();
   if channel.is_some() && current_place().channel == channel {
      return;
   }
   let guild = payload.guild().or_else(|| json.get("guild_id").and_then(|id| id.unsigned()));
   let place_bypassed =
      bypassed(MenuTarget::Guild, guild) || bypassed(MenuTarget::Channel, channel);
   let person_bypassed = bypassed(MenuTarget::User, author_id);
   if !place_bypassed && !person_bypassed {
      return;
   }
   let mentioned = mentions_me(&json, me, guild).await;
   let through = (place_bypassed && mentioned)
      || (person_bypassed && (guild.is_none() || (mentioned && options.allow_outside_dms)));
   if !through {
      return;
   }
   let name = ["global_name", "username"]
      .into_iter()
      .find_map(|key| author.get(key).and_then(|value| value.text()).filter(|text| !text.is_empty()))
      .unwrap_or_else(|| "New message".to_owned());
   let title = match place_label(channel, guild).await {
      Some(place) => format!("{name} ({place})"),
      None => name,
   };
   let body = snippet(&content);
   match (author_id, author.get("avatar").and_then(|avatar| avatar.text())) {
      (Some(id), Some(avatar)) if !avatar.is_empty() => {
         let url = format!("https://cdn.discordapp.com/avatars/{id}/{avatar}.png?size=128");
         notify_picture(&title, Some(&body), false, &url, PictureShape::Circle);
      },
      _ => notify(&title, Some(&body), false),
   }
}

fn menu_row(target: MenuTarget) -> MenuAction {
   MenuAction {
      row:         Choice {
         label:  "Bypass do not disturb".to_owned(),
         icon:   Some(Icon::Mana("Bell".to_owned())),
         danger: false,
      },
      priority:    0,
      conditional: true,
      children:    vec![Choice {
         label:  child_label(target, false).to_owned(),
         icon:   None,
         danger: false,
      }],
   }
}

const fn child_label(target: MenuTarget, on: bool) -> &'static str {
   match (target, on) {
      (MenuTarget::User, false) => "Let this person through",
      (MenuTarget::User, true) => "Stop letting this person through",
      (MenuTarget::Channel, false) => "Let this channel through",
      (MenuTarget::Channel, true) => "Stop letting this channel through",
      (MenuTarget::Guild, false) => "Let this server through",
      (MenuTarget::Guild, true) => "Stop letting this server through",
   }
}

struct BypassStatus;

#[velacord_sdk::plugin(
   grants: [gateway, gateway_send, discord_write],
   settings: Options,
   tags: Hook,
   description: "Still alerts you about chosen people, channels and servers while you are on do not disturb",
   warning: "Saves the IDs of the people, channels and servers you pick on this PC",
   version: "1.0.1",
   author: "Velacord",
)]
impl Plugin for BypassStatus {
   async fn init() -> Result<(), String> {
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = vec![
         subscribe(Hook::Created.into(), Event::MessageCreate.name(), all)
            .map_err(|err| format!("no message events: {err:?}"))?,
      ];
      for (hook, event) in [(Hook::Ready, Event::Ready.name()), (Hook::Sessions, "SESSIONS_REPLACE")] {
         match subscribe(hook.into(), event, all) {
            Ok(subscription) => hooks.push(subscription),
            Err(err) => write(Level::Info, &format!("{event} is not tracked: {err:?}")),
         }
      }
      let send = intercept_sends(Hook::Presence.into(), SendOp::PresenceUpdate.op())
         .inspect_err(|err| write(Level::Info, &format!("status changes are not tracked: {err:?}")))
         .ok();
      let menus = [
         (Hook::UserMenu, MenuTarget::User),
         (Hook::ChannelMenu, MenuTarget::Channel),
         (Hook::GuildMenu, MenuTarget::Guild),
      ]
      .into_iter()
      .filter_map(|(hook, target)| {
         add_menu_action(hook.into(), target, &menu_row(target))
            .inspect_err(|err| write(Level::Info, &format!("no menu row: {}", err.name())))
            .ok()
      })
      .collect();
      let (users, channels, guilds) = (
         load_list(MenuTarget::User),
         load_list(MenuTarget::Channel),
         load_list(MenuTarget::Guild),
      );
      STATE.with_borrow_mut(|state| {
         state.users = users;
         state.channels = channels;
         state.guilds = guilds;
         state.hooks = hooks;
         state.send = send;
         state.menus = menus;
      });
      read_status().await;
      Ok(())
   }

   fn gateway_send(_tag: Hook, _op: u32, d: String) -> SendVerdict {
      set_status(Value::parse(&d).as_ref().and_then(status_from));
      SendVerdict::Keep
   }

   async fn gateway_event(tag: Hook, payload: &Payload) {
      match tag {
         Hook::Created => handle(payload).await,
         Hook::Sessions => set_status(sessions_status(&payload.json())),
         Hook::Ready => {
            let json = payload.json();
            let from_sessions = json.get("sessions").and_then(|sessions| sessions_status(&sessions));
            set_status(from_sessions);
            read_status().await;
         },
         _ => {},
      }
   }

   fn menu_action_visible(_tag: Hook, target: MenuTarget, id: u64) -> bool {
      !(target == MenuTarget::User && Some(id) == current_user())
   }

   fn menu_children(_tag: Hook, target: MenuTarget, id: u64) -> Vec<Choice> {
      vec![Choice {
         label:  child_label(target, bypassed(target, Some(id))).to_owned(),
         icon:   None,
         danger: false,
      }]
   }

   async fn menu_action(_tag: Hook, _child: Option<u32>, target: MenuTarget, id: u64) {
      if in_settings(target, id) {
         toast("This one is in the plugin settings. Remove it there to stop the bypass");
         return;
      }
      let added = STATE.with_borrow_mut(|state| {
         let list = match target {
            MenuTarget::User => &mut state.users,
            MenuTarget::Channel => &mut state.channels,
            MenuTarget::Guild => &mut state.guilds,
         };
         let added = if list.remove(&id) {
            false
         } else {
            list.insert(id);
            true
         };
         save_list(target, list);
         added
      });
      toast(if added {
         "Added to the do not disturb bypass"
      } else {
         "Removed from the do not disturb bypass"
      });
   }
}
