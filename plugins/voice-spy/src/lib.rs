use std::{
   cell::RefCell,
   collections::{HashMap, HashSet, VecDeque},
};

use exports::velacord::plugin::ui_handler::Event as UiEvent;
use velacord::plugin::{
   discord::get as discord_get,
   gateway::{Filter, Payload, Subscription, subscribe},
   host::{current_user, defer, local_offset, now, sleep},
   json::{Kind as JsonKind, Value as Json},
   log::{Level, write},
   settings::{Kind, Spec, SwitchSpec, Value, define, get},
   stores::{Cell as SqlCell, sql},
   types::Place,
   ui::{
      Align, Button, ButtonStyle, Component, Mounted, Node, Panel, PanelButton, Space, Stack,
      Text, TextStyle, UserPanel, add_user_panel, notify, open_page, toast,
   },
};
use velacord_sdk::Event;

const ONLY_FRIENDS: &str = "onlyFriends";
const IGNORE_SELF: &str = "ignoreSelf";
const NOTIFY_JOIN: &str = "notifyJoin";
const NOTIFY_LEAVE: &str = "notifyLeave";
const NOTIFY_MOVE: &str = "notifyMove";
const NOTIFY_MUTE: &str = "notifyMute";
const NOTIFY_DEAFEN: &str = "notifyDeafen";
const NOTIFY_STREAM: &str = "notifyStream";
const SYSTEM_NOTIFICATIONS: &str = "desktopNotifications";
const SHOW_PANEL: &str = "showPanel";
const HISTORY_LIMIT: &str = "historyLimit";
const SHOW_HISTORY: &str = "showHistory";
const CLEAR_HISTORY: &str = "clearHistory";
const FRIEND: i64 = 1;
const FRIEND_TRIES: u32 = 12;
const FRIEND_RETRY_MS: u32 = 5000;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Voice,
   Batch,
   Passive,
   Ready,
   Supplemental,
   GuildCreate,
   RelationshipAdd,
   RelationshipRemove,
   PanelHistory,
   PageClear,
   PageRoot,
   FriendsRetry,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Voice {
   channel: u64,
   guild: Option<u64>,
   mute: bool,
   deaf: bool,
   stream: bool,
}

#[derive(Clone, Copy)]
enum Change {
   Joined(u64),
   Left(u64),
   Moved(u64, u64),
   Muted(u64, bool),
   Deafened(u64, bool),
   Streaming(u64, bool),
}

impl Change {
   const fn setting(self) -> &'static str {
      match self {
         Self::Joined(_) => NOTIFY_JOIN,
         Self::Left(_) => NOTIFY_LEAVE,
         Self::Moved(..) => NOTIFY_MOVE,
         Self::Muted(..) => NOTIFY_MUTE,
         Self::Deafened(..) => NOTIFY_DEAFEN,
         Self::Streaming(..) => NOTIFY_STREAM,
      }
   }

   const fn default_on(self) -> bool {
      !matches!(self, Self::Muted(..) | Self::Deafened(..))
   }
}

struct Entry {
   at: u64,
   text: String,
}

#[derive(Default)]
struct State {
   hooks: Vec<Subscription>,
   friends: HashSet<u64>,
   names: HashMap<u64, String>,
   voices: HashMap<u64, Voice>,
   labels: HashMap<u64, String>,
   guilds: HashMap<u64, String>,
   history: VecDeque<Entry>,
   panel: Option<UserPanel>,
   page: Option<Mounted>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn switch(key: &str, title: &str, description: &str, default: bool) -> Spec {
   Spec {
      key: key.to_owned(),
      title: title.to_owned(),
      description: Some(description.to_owned()),
      kind: Kind::Switch(SwitchSpec {
         default,
         holds: None,
      }),
   }
}

fn button_spec(key: &str, title: &str, description: &str) -> Spec {
   Spec {
      key: key.to_owned(),
      title: title.to_owned(),
      description: Some(description.to_owned()),
      kind: Kind::Button(None),
   }
}

fn define_settings() {
   define(&[
      switch(
         ONLY_FRIENDS,
         "Only Friends",
         "Only track friends (otherwise track all known users)",
         true,
      ),
      switch(
         NOTIFY_JOIN,
         "Notify Join",
         "Show a toast when someone joins a voice channel",
         true,
      ),
      switch(
         NOTIFY_LEAVE,
         "Notify Leave",
         "Show a toast when someone leaves a voice channel",
         true,
      ),
      switch(
         NOTIFY_MOVE,
         "Notify Move",
         "Show a toast when someone moves between voice channels",
         true,
      ),
      switch(
         NOTIFY_MUTE,
         "Notify Mute",
         "Show a toast when someone mutes or unmutes",
         false,
      ),
      switch(
         NOTIFY_DEAFEN,
         "Notify Deafen",
         "Show a toast when someone deafens or undeafens",
         false,
      ),
      switch(
         NOTIFY_STREAM,
         "Notify Stream",
         "Show a toast when someone starts or stops streaming",
         true,
      ),
      switch(
         SYSTEM_NOTIFICATIONS,
         "Desktop Notifications",
         "Also send an OS notification alongside the toast",
         false,
      ),
      Spec {
         key: HISTORY_LIMIT.to_owned(),
         title: "History Limit".to_owned(),
         description: Some("How many events to keep in the internal log".to_owned()),
         kind: Kind::Number(200.0),
      },
      switch(IGNORE_SELF, "Ignore Self", "Ignore your own voice events", true),
      switch(
         SHOW_PANEL,
         "Latest Activity Panel",
         "Show the latest voice activity above your account, with a button to open the history",
         false,
      ),
      button_spec(
         SHOW_HISTORY,
         "Show voice history",
         "Open the list of recent voice activity.",
      ),
      button_spec(CLEAR_HISTORY, "Clear history", "Forget all recent voice activity."),
   ]);
}

fn flag(key: &str, default: bool) -> bool {
   match get(key) {
      Value::Switch(on) => on,
      _ => default,
   }
}

fn history_limit() -> usize {
   match get(HISTORY_LIMIT) {
      Value::Number(limit) if limit.is_finite() => limit.clamp(10.0, 5000.0) as usize,
      _ => 200,
   }
}

fn id(json: &Json, key: &str) -> Option<u64> {
   json.get(key)?.unsigned()
}

fn truthy(json: &Json, key: &str) -> bool {
   json
      .get(key)
      .and_then(|value| value.boolean())
      .unwrap_or(false)
}

fn text(json: &Json, key: &str) -> Option<String> {
   json.get(key)?.text().filter(|text| !text.is_empty())
}

fn user_name(user: &Json) -> Option<String> {
   text(user, "global_name").or_else(|| text(user, "username"))
}

fn cell_text(cell: &SqlCell) -> Option<String> {
   match cell {
      SqlCell::Text(text) => Some(text.clone()),
      SqlCell::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
      _ => None,
   }
}

async fn stored_name(table: &str, path: &str, key: u64) -> Option<String> {
   let rows = sql(
      format!(
         "SELECT json_extract(CAST(v AS TEXT), '$.{path}') FROM {table} WHERE k LIKE ? OR k = ?"
      ),
      vec![format!("%:{key:0>20}"), key.to_string()],
   )
   .await
   .ok()?;
   rows
      .rows
      .into_iter()
      .find_map(|row| row.first().and_then(cell_text))
      .filter(|name| !name.is_empty())
}

async fn guild_name(guild: u64) -> Option<String> {
   if let Some(name) = STATE.with_borrow(|state| state.guilds.get(&guild).cloned()) {
      return Some(name);
   }
   let name = match stored_name("guilds", "properties.name", guild).await {
      Some(name) => Some(name),
      None => stored_name("guilds", "name", guild).await,
   }?;
   STATE.with_borrow_mut(|state| state.guilds.insert(guild, name.clone()));
   Some(name)
}

async fn channel_label(channel: u64, guild: Option<u64>) -> String {
   if let Some(label) = STATE.with_borrow(|state| state.labels.get(&channel).cloned()) {
      return label;
   }
   let mut name = stored_name("channels", "name", channel).await;
   let mut guild = guild;
   if name.is_none()
      && let Ok(response) = discord_get(format!("/channels/{channel}")).await
      && (200..300).contains(&response.status)
      && let Some(found) = Json::parse(&response.body)
   {
      name = text(&found, "name");
      guild = guild.or_else(|| id(&found, "guild_id"));
   }
   let label = match (name, guild) {
      (Some(name), Some(guild)) => match guild_name(guild).await {
         Some(server) => format!("{name} ({server})"),
         None => name,
      },
      (Some(name), None) => name,
      (None, Some(_)) => "a voice channel".to_owned(),
      (None, None) => "a private call".to_owned(),
   };
   STATE.with_borrow_mut(|state| state.labels.insert(channel, label.clone()));
   label
}

fn collect(json: &Json, guild: Option<u64>, found: &mut Vec<(Json, Option<u64>)>) {
   match json.kind() {
      JsonKind::Array => {
         for item in json.items() {
            collect(&item, guild, found);
         }
      },
      JsonKind::Object => {
         let guild = id(json, "guild_id").or(guild);
         if json.get("user_id").is_some() {
            if let Some(copy) = Json::parse(&json.to_text()) {
               found.push((copy, guild));
            }
            return;
         }
         let inner = id(json, "id").or(guild);
         for key in ["voice_states", "guilds"] {
            if let Some(list) = json.get(key) {
               collect(&list, if key == "guilds" { None } else { inner }, found);
            }
         }
      },
      _ => {},
   }
}

fn remember_name(user: u64, state: &Json) {
   let name = state.get("member").and_then(|member| {
      member
         .get("user")
         .and_then(|user| user_name(&user))
         .or_else(|| text(&member, "nick"))
   });
   if let Some(name) = name {
      STATE.with_borrow_mut(|state| {
         state.names.entry(user).or_insert(name);
      });
   }
}

fn tracked(user: u64) -> bool {
   if flag(IGNORE_SELF, true) && current_user() == Some(user) {
      return false;
   }
   !flag(ONLY_FRIENDS, true) || STATE.with_borrow(|state| state.friends.contains(&user))
}

fn apply(user: u64, now_in: Option<Voice>) -> Vec<Change> {
   let before = STATE.with_borrow_mut(|state| match now_in {
      Some(voice) => state.voices.insert(user, voice),
      None => state.voices.remove(&user),
   });
   let mut changes = Vec::new();
   match (before, now_in) {
      (None, Some(after)) => changes.push(Change::Joined(after.channel)),
      (Some(before), None) => changes.push(Change::Left(before.channel)),
      (Some(before), Some(after)) => {
         if before.channel != after.channel {
            changes.push(Change::Moved(before.channel, after.channel));
         }
         if before.mute != after.mute {
            changes.push(Change::Muted(after.channel, after.mute));
         }
         if before.deaf != after.deaf {
            changes.push(Change::Deafened(after.channel, after.deaf));
         }
         if before.stream != after.stream {
            changes.push(Change::Streaming(after.channel, after.stream));
         }
      },
      (None, None) => {},
   }
   changes
}

fn voice_of(state: &Json, guild: Option<u64>) -> Option<Voice> {
   Some(Voice {
      channel: id(state, "channel_id")?,
      guild,
      mute: truthy(state, "self_mute"),
      deaf: truthy(state, "self_deaf"),
      stream: truthy(state, "self_stream"),
   })
}

fn seed(json: &Json) {
   let mut found = Vec::new();
   collect(json, None, &mut found);
   for (state, guild) in found {
      if let Some(user) = id(&state, "user_id") {
         remember_name(user, &state);
         let _ = apply(user, voice_of(&state, guild));
      }
   }
}

async fn display_name(user: u64) -> String {
   if let Some(name) = STATE.with_borrow(|state| state.names.get(&user).cloned()) {
      return name;
   }
   let name = stored_name("users", "global_name", user)
      .await
      .or(stored_name("users", "username", user).await);
   match name {
      Some(name) => {
         STATE.with_borrow_mut(|state| state.names.insert(user, name.clone()));
         name
      },
      None => format!("User {user}"),
   }
}

async fn describe(name: &str, change: Change, guild: Option<u64>) -> String {
   match change {
      Change::Joined(channel) => {
         format!("\u{1F50A} {name} joined {}", channel_label(channel, guild).await)
      },
      Change::Left(channel) => {
         format!("\u{1F6AA} {name} left {}", channel_label(channel, guild).await)
      },
      Change::Moved(from, to) => {
         format!(
            "\u{21AA}\u{FE0F} {name} moved from {} \u{2192} {}",
            channel_label(from, guild).await,
            channel_label(to, guild).await
         )
      },
      Change::Muted(channel, on) => {
         format!(
            "{} {name} {} ({})",
            if on { "\u{1F507}" } else { "\u{1F399}\u{FE0F}" },
            if on { "muted" } else { "unmuted" },
            channel_label(channel, guild).await
         )
      },
      Change::Deafened(channel, on) => {
         format!(
            "{} {name} {} ({})",
            if on { "\u{1F649}" } else { "\u{1F442}" },
            if on { "deafened" } else { "undeafened" },
            channel_label(channel, guild).await
         )
      },
      Change::Streaming(channel, on) => {
         format!(
            "{} {name} {} ({})",
            if on { "\u{1F3AC}" } else { "\u{23F9}\u{FE0F}" },
            if on {
               "started streaming"
            } else {
               "stopped streaming"
            },
            channel_label(channel, guild).await
         )
      },
   }
}

fn clock(at: u64) -> String {
   let offset = i64::from(local_offset(at).unwrap_or(0)) * 1000;
   let local = at.checked_add_signed(offset).unwrap_or(at) / 1000;
   let seconds = local % 86_400;
   format!(
      "{:02}:{:02}:{:02}",
      seconds / 3600,
      seconds % 3600 / 60,
      seconds % 60
   )
}

fn panel(latest: &str) -> Panel {
   Panel {
      image: None,
      title: "Voice activity".to_owned(),
      subtitle: latest.to_owned(),
      progress: None,
      buttons: vec![PanelButton {
         tag: Hook::PanelHistory.into(),
         label: "Show voice history".to_owned(),
         icon: None,
         active: false,
      }],
   }
}

fn show_panel(on: bool) {
   if !on {
      STATE.with_borrow_mut(|state| state.panel = None);
      return;
   }
   if STATE.with_borrow(|state| state.panel.is_some()) {
      return;
   }
   let latest = STATE.with_borrow(|state| state.history.back().map(|entry| entry.text.clone()));
   let made = match &latest {
      Some(text) => add_user_panel(Some(&panel(text))),
      None => add_user_panel(None),
   };
   match made {
      Ok(made) => STATE.with_borrow_mut(|state| state.panel = Some(made)),
      Err(err) => write(Level::Info, &format!("no activity panel: {}", err.name())),
   }
}

fn announce(text: String) {
   toast(&text);
   if flag(SYSTEM_NOTIFICATIONS, false) {
      notify("VoiceSpy", Some(&text), false);
   }
   let limit = history_limit();
   STATE.with_borrow_mut(|state| {
      if let Some(shown) = &state.panel {
         shown.update(Some(&panel(&text)));
      }
      state.history.push_back(Entry { at: now(), text });
      while state.history.len() > limit {
         state.history.pop_front();
      }
   });
}

async fn handle(state: &Json, guild: Option<u64>) {
   let Some(user) = id(state, "user_id") else {
      return;
   };
   remember_name(user, state);
   let changes = apply(user, voice_of(state, guild));
   report(user, changes, guild).await;
}

async fn report(user: u64, changes: Vec<Change>, guild: Option<u64>) {
   if changes.is_empty() || !tracked(user) {
      return;
   }
   let wanted = changes
      .into_iter()
      .filter(|change| flag(change.setting(), change.default_on()))
      .collect::<Vec<_>>();
   if wanted.is_empty() {
      return;
   }
   let name = display_name(user).await;
   for change in wanted {
      let text = describe(&name, change, guild).await;
      announce(text);
   }
}

fn read_friends(list: &Json) {
   let mut friends = HashSet::new();
   let mut names = Vec::new();
   for relationship in list.items() {
      if relationship.get("type").and_then(|kind| kind.integer()) != Some(FRIEND) {
         continue;
      }
      let user = relationship.get("user");
      let Some(friend) =
         id(&relationship, "id").or_else(|| user.as_ref().and_then(|user| id(user, "id")))
      else {
         continue;
      };
      friends.insert(friend);
      if let Some(name) = user.as_ref().and_then(user_name) {
         names.push((friend, name));
      }
   }
   STATE.with_borrow_mut(|state| {
      state.friends = friends;
      for (friend, name) in names {
         state.names.insert(friend, name);
      }
   });
}

async fn load_friends() -> bool {
   match discord_get("/users/@me/relationships".to_owned()).await {
      Ok(response) if (200..300).contains(&response.status) => match Json::parse(&response.body) {
         Some(list) => {
            read_friends(&list);
            true
         },
         None => false,
      },
      Ok(response) => {
         write(
            Level::Warn,
            &format!("friends list: code {}", response.status),
         );
         false
      },
      Err(err) => {
         write(Level::Warn, &format!("friends list: {}", err.name()));
         false
      },
   }
}

async fn retry_friends() {
   for _ in 0..FRIEND_TRIES {
      sleep(FRIEND_RETRY_MS).await;
      if STATE.with_borrow(|state| !state.friends.is_empty()) || load_friends().await {
         return;
      }
   }
   toast("VoiceSpy couldn't load your friends list. Restart Discord to try again.");
}

fn text_node(value: &str, style: TextStyle) -> Result<Node, String> {
   Node::create(
      Hook::PageRoot.into(),
      &Component::Text(Text {
         value: value.to_owned(),
         style,
         color: None,
      }),
   )
   .map_err(|err| err.name().to_owned())
}

fn stack(gap: Space, align: Align, wrap: bool) -> Stack {
   Stack {
      gap,
      align,
      wrap,
   }
}

fn layout(component: &Component) -> Result<Node, String> {
   Node::create(Hook::PageRoot.into(), component).map_err(|err| err.name().to_owned())
}

fn open_history() -> Result<(), String> {
   let lines = STATE.with_borrow(|state| {
      state
         .history
         .iter()
         .rev()
         .map(|entry| (clock(entry.at), entry.text.clone()))
         .collect::<Vec<_>>()
   });
   if lines.is_empty() {
      toast("VoiceSpy: no history yet");
      return Ok(());
   }
   let root = layout(&Component::Column(stack(Space::Md, Align::Stretch, false)))?;
   root.insert(
      &text_node(
         &format!("{} events, kept while Discord is open", lines.len()),
         TextStyle::Muted,
      )?,
      None,
   );
   let list = layout(&Component::Column(stack(Space::Sm, Align::Stretch, false)))?;
   for (time, line) in &lines {
      let entry = layout(&Component::Row(stack(Space::Md, Align::Start, false)))?;
      entry.insert(&text_node(time, TextStyle::Muted)?, None);
      entry.insert(&text_node(line, TextStyle::Body)?, None);
      list.insert(&entry, None);
   }
   root.insert(&list, None);
   let clear = Node::create(
      Hook::PageClear.into(),
      &Component::Button(Button {
         label: "Clear history".to_owned(),
         icon: None,
         style: ButtonStyle::Secondary,
         active: false,
         disabled: false,
      }),
   )
   .map_err(|err| err.name())?;
   root.insert(&clear, None);
   let mounted = open_page("Voice history", &root).map_err(|err| err.name())?;
   STATE.with_borrow_mut(|state| state.page = Some(mounted));
   Ok(())
}

fn clear_history() {
   let count = STATE.with_borrow_mut(|state| {
      let count = state.history.len();
      state.history.clear();
      state.page = None;
      if let Some(shown) = &state.panel {
         shown.update(None);
      }
      count
   });
   toast(&format!("History cleared ({count} events)"));
}

fn show_history() {
   if let Err(reason) = open_history() {
      write(Level::Warn, &format!("history page: {reason}"));
      toast("Could not open the voice history");
   }
}

struct VoiceSpy;

#[velacord_sdk::plugin(
   tags: Hook,
   grants: [gateway, discord_read],
   description: "Live tracker for your friends' voice activity in the servers you share with them. See who joins, leaves, mutes, deafens or streams. It only reads what Discord already sends you.",
   version: "1.1.2",
   author: "Velacord",
)]
impl Plugin for VoiceSpy {
   async fn init() -> Result<(), String> {
      define_settings();
      let all = Filter {
         channel: None,
         guild: None,
         author: None,
      };
      let mut hooks = vec![subscribe(
         Hook::Voice.into(),
         Event::VoiceStateUpdate.name(),
         all,
      )?];
      for (hook, event) in [
         (Hook::Batch, Event::VoiceStateUpdateBatch),
         (Hook::Passive, Event::PassiveUpdateV2),
         (Hook::Ready, Event::Ready),
         (Hook::Supplemental, Event::ReadySupplemental),
         (Hook::GuildCreate, Event::GuildCreate),
         (Hook::RelationshipAdd, Event::RelationshipAdd),
         (Hook::RelationshipRemove, Event::RelationshipRemove),
      ] {
         match subscribe(hook.into(), event.name(), all) {
            Ok(subscription) => hooks.push(subscription),
            Err(err) => write(
               Level::Info,
               &format!("{} is not followed: {err:?}", event.name()),
            ),
         }
      }
      STATE.with_borrow_mut(|state| state.hooks = hooks);
      show_panel(flag(SHOW_PANEL, false));
      if !load_friends().await {
         defer(Hook::FriendsRetry.into(), 0);
      }
      Ok(())
   }

   async fn deferred(tag: Hook, _id: u64) {
      if matches!(tag, Hook::FriendsRetry) {
         retry_friends().await;
      }
   }

   async fn gateway_event(tag: Hook, payload: &Payload) {
      let json = payload.json();
      match tag {
         Hook::Voice => {
            let guild = id(&json, "guild_id");
            handle(&json, guild).await;
         },
         Hook::Batch => {
            let mut found = Vec::new();
            collect(&json, None, &mut found);
            for (state, guild) in found {
               handle(&state, guild).await;
            }
         },
         Hook::Passive => {
            let guild = id(&json, "guild_id");
            for state in json
               .get("updated_voice_states")
               .map(|list| list.items())
               .unwrap_or_default()
            {
               handle(&state, guild).await;
            }
            for user in json
               .get("removed_voice_states")
               .map(|list| list.items())
               .unwrap_or_default()
            {
               let Some(user) = user.unsigned() else {
                  continue;
               };
               let here = STATE.with_borrow(|state| {
                  state
                     .voices
                     .get(&user)
                     .is_some_and(|voice| voice.guild == guild)
               });
               if here {
                  let changes = apply(user, None);
                  report(user, changes, guild).await;
               }
            }
         },
         Hook::Ready => {
            if let Some(list) = json.get("relationships") {
               read_friends(&list);
            }
            seed(&json);
         },
         Hook::Supplemental | Hook::GuildCreate => seed(&json),
         Hook::RelationshipAdd => {
            if json.get("type").and_then(|kind| kind.integer()) == Some(FRIEND)
               && let Some(friend) = id(&json, "id")
            {
               let name = json.get("user").and_then(|user| user_name(&user));
               STATE.with_borrow_mut(|state| {
                  state.friends.insert(friend);
                  if let Some(name) = name {
                     state.names.insert(friend, name);
                  }
               });
            }
         },
         Hook::RelationshipRemove => {
            if let Some(user) = id(&json, "id") {
               STATE.with_borrow_mut(|state| state.friends.remove(&user));
            }
         },
         _ => {},
      }
   }

   async fn ui_event(tag: Hook, event: UiEvent, _place: Place) {
      if !matches!(event, UiEvent::Press) {
         return;
      }
      match tag {
         Hook::PanelHistory => show_history(),
         Hook::PageClear => clear_history(),
         _ => {},
      }
   }

   async fn setting_changed(key: String, _value: Value) {
      match key.as_str() {
         SHOW_PANEL => show_panel(flag(SHOW_PANEL, false)),
         HISTORY_LIMIT => {
            let limit = history_limit();
            STATE.with_borrow_mut(|state| {
               while state.history.len() > limit {
                  state.history.pop_front();
               }
            });
         },
         _ => {},
      }
   }

   async fn setting_pressed(key: String) {
      match key.as_str() {
         SHOW_HISTORY => show_history(),
         CLEAR_HISTORY => clear_history(),
         _ => {},
      }
   }
}
