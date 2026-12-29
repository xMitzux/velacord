use std::{
   cell::RefCell,
   collections::{
      HashMap,
      HashSet,
      VecDeque,
   },
};

use velacord_sdk::{
   Spot,
   Tree,
   app,
   data,
   events::{
      self,
      Event,
      Heard,
      Listener,
      Only,
   },
   options::{
      self,
      Control,
      OptionRow,
      Switch,
      Value,
   },
   past,
   rest,
   screen::{
      self,
      Note,
      Panel,
      PanelButton,
      Shown,
      UserPanel,
   },
   view::{
      self,
      Align,
      Button,
      ButtonLook,
      Gap,
      Lettering,
      Node,
      Part,
      Stack,
      Words,
   },
};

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
   guild:   Option<u64>,
   mute:    bool,
   deaf:    bool,
   stream:  bool,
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
   at:   u64,
   text: String,
}

#[derive(Default)]
struct State {
   hooks:   Vec<Listener>,
   friends: HashSet<u64>,
   names:   HashMap<u64, String>,
   voices:  HashMap<u64, Voice>,
   labels:  HashMap<u64, String>,
   guilds:  HashMap<u64, String>,
   history: VecDeque<Entry>,
   panel:   Option<UserPanel>,
   page:    Option<Shown>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn switch(key: &str, title: &str, description: &str, default: bool) -> OptionRow {
   OptionRow {
      key:     key.to_owned(),
      title:   title.to_owned(),
      about:   Some(description.to_owned()),
      control: Control::Switch(Switch {
         on:    default,
         holds: None,
      }),
   }
}

fn button_spec(key: &str, title: &str, description: &str) -> OptionRow {
   OptionRow {
      key:     key.to_owned(),
      title:   title.to_owned(),
      about:   Some(description.to_owned()),
      control: Control::Button(None),
   }
}

fn define_settings() {
   options::show(&[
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
      OptionRow {
         key:     HISTORY_LIMIT.to_owned(),
         title:   "History Limit".to_owned(),
         about:   Some("How many events to keep in the internal log".to_owned()),
         control: Control::Number(200.0),
      },
      switch(
         IGNORE_SELF,
         "Ignore Self",
         "Ignore your own voice events",
         true,
      ),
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
      button_spec(
         CLEAR_HISTORY,
         "Clear history",
         "Forget all recent voice activity.",
      ),
   ]);
}

fn flag(key: &str, default: bool) -> bool {
   match options::read(key) {
      Value::Switch(on) => on,
      _ => default,
   }
}

fn history_limit() -> usize {
   match options::read(HISTORY_LIMIT) {
      Value::Number(limit) if limit.is_finite() => limit.clamp(10.0, 5000.0) as usize,
      _ => 200,
   }
}

fn id(json: &Tree, key: &str) -> Option<u64> {
   json.field(key)?.as_id()
}

fn truthy(json: &Tree, key: &str) -> bool {
   json
      .field(key)
      .and_then(|value| value.as_truth())
      .unwrap_or(false)
}

fn text(json: &Tree, key: &str) -> Option<String> {
   json.field(key)?.as_text().filter(|text| !text.is_empty())
}

fn user_name(user: &Tree) -> Option<String> {
   text(user, "global_name").or_else(|| text(user, "username"))
}

fn cell_text(cell: &past::Cell) -> Option<String> {
   match cell {
      past::Cell::Text(text) => Some(text.clone()),
      past::Cell::Bytes(bytes) => String::from_utf8(bytes.clone()).ok(),
      _ => None,
   }
}

async fn stored_name(table: &str, path: &str, key: u64) -> Option<String> {
   let rows = past::ask(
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
      && let Ok(response) = rest::get(format!("/channels/{channel}")).await
      && (200..300).contains(&response.status)
      && let Some(found) = response.body.tree()
   {
      name = text(&found, "name");
      guild = guild.or_else(|| id(&found, "guild_id"));
   }
   let label = match (name, guild) {
      (Some(name), Some(guild)) => {
         match guild_name(guild).await {
            Some(server) => format!("{name} ({server})"),
            None => name,
         }
      },
      (Some(name), None) => name,
      (None, Some(_)) => "a voice channel".to_owned(),
      (None, None) => "a private call".to_owned(),
   };
   STATE.with_borrow_mut(|state| state.labels.insert(channel, label.clone()));
   label
}

fn collect(json: &Tree, guild: Option<u64>, found: &mut Vec<(Tree, Option<u64>)>) {
   match json.sort() {
      data::Kind::List => {
         for item in json.items() {
            collect(&item, guild, found);
         }
      },
      data::Kind::Object => {
         let guild = id(json, "guild_id").or(guild);
         if json.at("user_id").is_some() {
            if let Some(state) = json.at("") {
               found.push((state, guild));
            }
            return;
         }
         let inner = id(json, "id").or(guild);
         for key in ["voice_states", "guilds"] {
            if let Some(list) = json.field(key) {
               collect(&list, if key == "guilds" { None } else { inner }, found);
            }
         }
      },
      _ => {},
   }
}

fn remember_name(user: u64, state: &Tree) {
   let name = state.at("member").and_then(|member| {
      member
         .at("user")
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
   if flag(IGNORE_SELF, true) && app::me() == Some(user) {
      return false;
   }
   !flag(ONLY_FRIENDS, true) || STATE.with_borrow(|state| state.friends.contains(&user))
}

fn apply(user: u64, now_in: Option<Voice>) -> Vec<Change> {
   let before = STATE.with_borrow_mut(|state| {
      match now_in {
         Some(voice) => state.voices.insert(user, voice),
         None => state.voices.remove(&user),
      }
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

fn voice_of(state: &Tree, guild: Option<u64>) -> Option<Voice> {
   Some(Voice {
      channel: id(state, "channel_id")?,
      guild,
      mute: truthy(state, "self_mute"),
      deaf: truthy(state, "self_deaf"),
      stream: truthy(state, "self_stream"),
   })
}

fn seed(json: &Tree) {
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
         format!(
            "\u{1F50A} {name} joined {}",
            channel_label(channel, guild).await
         )
      },
      Change::Left(channel) => {
         format!(
            "\u{1F6AA} {name} left {}",
            channel_label(channel, guild).await
         )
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
   let offset = i64::from(app::utc_offset(at).unwrap_or(0)) * 1000;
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
      picture:  None,
      title:    "Voice activity".to_owned(),
      subtitle: latest.to_owned(),
      bar:      None,
      buttons:  vec![PanelButton {
         tag:    Hook::PanelHistory.into(),
         label:  "Show voice history".to_owned(),
         icon:   None,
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
      Some(text) => screen::add_panel(Some(&panel(text))),
      None => screen::add_panel(None),
   };
   match made {
      Ok(made) => STATE.with_borrow_mut(|state| state.panel = Some(made)),
      Err(err) => app::note(&format!("no activity panel: {}", err.name())),
   }
}

fn announce(text: String) {
   screen::toast(&text);
   if flag(SYSTEM_NOTIFICATIONS, false) {
      screen::notify(&Note::new("VoiceSpy", &text));
   }
   let limit = history_limit();
   STATE.with_borrow_mut(|state| {
      if let Some(shown) = &state.panel {
         shown.show(Some(&panel(&text)));
      }
      state.history.push_back(Entry {
         at: app::clock(),
         text,
      });
      while state.history.len() > limit {
         state.history.pop_front();
      }
   });
}

async fn handle(state: &Tree, guild: Option<u64>) {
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

fn read_friends(list: &Tree) {
   let mut friends = HashSet::new();
   let mut names = Vec::new();
   for relationship in list.items() {
      if relationship.whole("type") != Some(FRIEND) {
         continue;
      }
      let user = relationship.at("user");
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
   match rest::get("/users/@me/relationships".to_owned()).await {
      Ok(response) if (200..300).contains(&response.status) => {
         match response.body.tree() {
            Some(list) => {
               read_friends(&list);
               true
            },
            None => false,
         }
      },
      Ok(response) => {
         app::warn(&format!("friends list: code {}", response.status));
         false
      },
      Err(err) => {
         app::warn(&format!("friends list: {}", err.name()));
         false
      },
   }
}

async fn retry_friends() {
   for _ in 0..FRIEND_TRIES {
      app::sleep(FRIEND_RETRY_MS).await;
      if STATE.with_borrow(|state| !state.friends.is_empty()) || load_friends().await {
         return;
      }
   }
   screen::toast("VoiceSpy couldn't load your friends list. Restart Discord to try again.");
}

fn text_node(value: &str, style: Lettering) -> Result<Node, String> {
   Node::new(
      Hook::PageRoot.into(),
      &Part::Words(Words {
         text:      value.to_owned(),
         lettering: style,
         color:     None,
      }),
   )
   .map_err(|err| err.name().to_owned())
}

fn stack(gap: Gap, align: Align, wrap: bool) -> Stack {
   Stack {
      gap,
      align,
      wraps: wrap,
   }
}

fn layout(component: &Part) -> Result<Node, String> {
   Node::new(Hook::PageRoot.into(), component).map_err(|err| err.name().to_owned())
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
      screen::toast("VoiceSpy: no history yet");
      return Ok(());
   }
   let root = layout(&Part::Column(stack(Gap::Medium, Align::Stretch, false)))?;
   root.put(
      &text_node(
         &format!("{} events, kept while Discord is open", lines.len()),
         Lettering::Quiet,
      )?,
      None,
   );
   let list = layout(&Part::Column(stack(Gap::Small, Align::Stretch, false)))?;
   for (time, line) in &lines {
      let entry = layout(&Part::Row(stack(Gap::Medium, Align::Start, false)))?;
      entry.put(&text_node(time, Lettering::Quiet)?, None);
      entry.put(&text_node(line, Lettering::Normal)?, None);
      list.put(&entry, None);
   }
   root.put(&list, None);
   let clear = Node::new(
      Hook::PageClear.into(),
      &Part::Button(Button {
         label:    "Clear history".to_owned(),
         icon:     None,
         look:     ButtonLook::Second,
         active:   false,
         disabled: false,
      }),
   )
   .map_err(|err| err.name())?;
   root.put(&clear, None);
   let mounted = screen::open_page("Voice history", &root).map_err(|err| err.name())?;
   STATE.with_borrow_mut(|state| state.page = Some(mounted));
   Ok(())
}

fn clear_history() {
   let count = STATE.with_borrow_mut(|state| {
      let count = state.history.len();
      state.history.clear();
      state.page = None;
      if let Some(shown) = &state.panel {
         shown.show(None);
      }
      count
   });
   screen::toast(&format!("History cleared ({count} events)"));
}

fn show_history() {
   if let Err(reason) = open_history() {
      app::warn(&format!("history page: {reason}"));
      screen::toast("Could not open the voice history");
   }
}

struct VoiceSpy;

#[velacord_sdk::plugin(
   tags: Hook,
   description: "Live tracker for your friends' voice activity in the servers you share with them. See who joins, leaves, mutes, deafens or streams. It only reads what Discord already sends you.",
   version: "1.1.2",
   author: "Velacord",
)]
impl Plugin for VoiceSpy {
   async fn start() -> Result<(), String> {
      define_settings();
      let all = Only::ALL;
      let mut hooks = vec![events::listen(Hook::Voice, Event::VoiceStateUpdate, all)?];
      for (hook, event) in [
         (Hook::Batch, Event::VoiceStateUpdateBatch),
         (Hook::Passive, Event::PassiveUpdateV2),
         (Hook::Ready, Event::Ready),
         (Hook::Supplemental, Event::ReadySupplemental),
         (Hook::GuildCreate, Event::GuildCreate),
         (Hook::RelationshipAdd, Event::RelationshipAdd),
         (Hook::RelationshipRemove, Event::RelationshipRemove),
      ] {
         match events::listen(hook, event, all) {
            Ok(subscription) => hooks.push(subscription),
            Err(err) => app::note(&format!("{} is not followed: {err:?}", event.name())),
         }
      }
      STATE.with_borrow_mut(|state| state.hooks = hooks);
      show_panel(flag(SHOW_PANEL, false));
      if !load_friends().await {
         app::later(Hook::FriendsRetry, 0);
      }
      Ok(())
   }

   async fn later(tag: Hook, _id: u64) {
      if matches!(tag, Hook::FriendsRetry) {
         retry_friends().await;
      }
   }

   async fn heard(tag: Hook, payload: &Heard) {
      let json = payload;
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
            for state in json.list("updated_voice_states") {
               handle(&state, guild).await;
            }
            for user in json.list("removed_voice_states") {
               let Some(user) = user.as_id() else {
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
            if let Some(list) = json.at("relationships") {
               read_friends(&list);
            }
            seed(&json);
         },
         Hook::Supplemental | Hook::GuildCreate => seed(&json),
         Hook::RelationshipAdd => {
            if json.whole("type") == Some(FRIEND)
               && let Some(friend) = id(&json, "id")
            {
               let name = json.at("user").and_then(|user| user_name(&user));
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

   async fn touched(tag: Hook, event: view::Touch, _place: Spot) {
      if !matches!(event, view::Touch::Pressed) {
         return;
      }
      match tag {
         Hook::PanelHistory => show_history(),
         Hook::PageClear => clear_history(),
         _ => {},
      }
   }

   async fn changed(key: String, _value: Value) {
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

   async fn pressed(key: String) {
      match key.as_str() {
         SHOW_HISTORY => show_history(),
         CLEAR_HISTORY => clear_history(),
         _ => {},
      }
   }
}
