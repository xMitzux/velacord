use std::{
   collections::BTreeMap,
   path::{
      Path,
      PathBuf,
   },
   sync::{
      Arc,
      Condvar,
      LazyLock,
      Mutex,
      PoisonError,
      Weak,
      atomic::{
         AtomicU64,
         Ordering,
      },
      mpsc,
   },
   time::{
      Duration,
      Instant,
      SystemTime,
      UNIX_EPOCH,
   },
};

use phoenix_sigs::registry::EventId;
use serde_json::{
   Value as Json,
   value::RawValue,
};
use wasmtime::component::{
   Accessor,
   HasSelf,
   Resource,
};

use crate::{
   ButtonSpec,
   Picker,
   Choice,
   Chosen,
   Control,
   Decoration,
   Holding,
   IconSpec,
   MenuEntry,
   MountSlot,
   PageControl,
   PanelButtonSpec,
   PanelSpec,
   Person,
   ProgressSpec,
   Setting,
   ShortcutSpec,
   Tweak,
   UiRefusal,
   delays::{
      self,
      Step,
   },
   discord::{
      Authorization,
      RequestAction,
   },
   gateway::{
      Owner,
      SendAction,
      SendHandler,
      WasmSend,
   },
   permissions::{
      Links,
      Permission,
      Permissions,
      UrlHost,
      url_host,
      web_url,
   },
   wasm::{
      Guest,
      OWNED,
      Shared,
      actions,
      bindings::{
         exports::velacord::plugin::{
            gateway_send_handler::Verdict as FrameVerdict,
            messages_handler::Verdict as SendVerdict,
            rewrite_handler::Verdict,
            ui_handler::Event as UiEvent,
         },
         velacord::plugin::{
            discord,
            discord_write,
            gateway,
            gateway_send,
            host,
            http,
            log as guest_log,
            messages,
            native,
            rewrite,
            settings,
            storage,
            stores,
            tweaks,
            types::{
               self,
               Icon,
               Place,
            },
            ui,
         },
      },
      endpoint,
      entities::{
         self,
         Body,
         Doc,
         Entity,
         Lease,
      },
      packed::Packed,
      pages::{
         self,
         Made,
         NodeData,
      },
      picks::PickHook,
      session::{
         Session,
         detach,
         exec,
         off_thread,
      },
      tabs::ProfileTab,
   },
};

static NEXT: AtomicU64 = AtomicU64::new(1);

pub(crate) fn next_id() -> u64 {
   OWNED | NEXT.fetch_add(1, Ordering::Relaxed)
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
   mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

static SEEN: LazyLock<Mutex<crate::js::SeenUrls>> = LazyLock::new(Mutex::default);

fn seen(url: &str) -> bool {
   lock(&SEEN).contains(url)
}

fn remember(links: &Links) {
   let mut seen = lock(&SEEN);
   for url in links.urls() {
      seen.insert(url);
   }
}

fn snowflake(json: Option<&Json>) -> Option<u64> {
   json?.as_str()?.parse().ok()
}

impl types::Host for Guest {}

impl host::Host for Guest {
   fn running_on(&mut self) -> types::Platform {
      if cfg!(target_os = "android") {
         types::Platform::Android
      } else if cfg!(target_os = "ios") {
         types::Platform::Ios
      } else if cfg!(windows) {
         types::Platform::Windows
      } else if cfg!(target_os = "macos") {
         types::Platform::Macos
      } else {
         types::Platform::Linux
      }
   }

   fn velacord_version(&mut self) -> String {
      crate::update::VERSION.to_owned()
   }

   fn current_user(&mut self) -> Option<u64> {
      crate::account::current_user()
   }

   fn now(&mut self) -> u64 {
      SystemTime::now()
         .duration_since(UNIX_EPOCH)
         .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
         })
   }

   fn local_offset(&mut self, at: u64) -> Option<i32> {
      crate::markup::utc_offset(at)
   }

   fn delays(&mut self) -> Vec<host::Delay> {
      delays::recent()
         .into_iter()
         .map(|delay| {
            host::Delay {
               at:     delay.at,
               held:   match delay.step {
                  Step::Loading => host::Held::Loading,
                  Step::Sending => host::Held::Sending,
               },
               ms:     delay.ms,
               plugin: crate::display::display_name(&delay.plugin),
            }
         })
         .collect()
   }

   fn defer(&mut self, tag: u32, id: u64) {
      let Some(session) = self.session.upgrade() else {
         return;
      };
      session.run(Box::new(move |accessor, exports| {
         Box::pin(async move { exports.lifecycle.call_deferred(accessor, tag, id).await })
      }));
   }
}

const TREE_DEPTH: usize = 64;

impl<T: Send> host::HostWithStore<T> for HasSelf<Guest> {
   async fn sleep(_accessor: &Accessor<T, Self>, ms: u32) {
      let Some(exec) = exec() else {
         return;
      };
      let _ = exec
         .sleep(Duration::from_millis(ms.min(3_600_000).into()))
         .await;
   }
}

impl guest_log::Host for Guest {
   fn write(&mut self, level: guest_log::Level, text: String) {
      let name = &self.plugin.name;
      match level {
         guest_log::Level::Debug => log::debug!("[{name}] {text}"),
         guest_log::Level::Info => log::info!("[{name}] {text}"),
         guest_log::Level::Warn => log::warn!("[{name}] {text}"),
         guest_log::Level::Error => log::error!("[{name}] {text}"),
      }
   }
}

const STORED_REST: Duration = Duration::from_mins(5);

#[derive(Default)]
pub(crate) struct Stored {
   values:  Option<BTreeMap<String, Box<RawValue>>>,
   used:    Option<Instant>,
   watched: bool,
   dirty:   bool,
   writing: bool,
   failed:  bool,
}

impl Stored {
   fn rest(&mut self) -> Option<Duration> {
      if self.dirty || self.writing || self.failed {
         return Some(STORED_REST);
      }
      let left = self
         .used
         .map(|used| STORED_REST.saturating_sub(used.elapsed()))
         .filter(|left| !left.is_zero());
      if left.is_none() {
         self.values = None;
         self.watched = false;
      }
      left
   }
}

fn rest_later(stored: &Arc<Mutex<Stored>>, wait: Duration) -> bool {
   let Some(exec) = exec() else {
      return false;
   };
   let stored = Arc::downgrade(stored);
   exec.after(
      wait,
      Box::new(move || {
         let Some(stored) = stored.upgrade() else {
            return;
         };
         let left = lock(&stored).rest();
         if let Some(left) = left
            && !rest_later(&stored, left)
         {
            lock(&stored).watched = false;
         }
      }),
   );
   true
}

static STORED: Mutex<BTreeMap<PathBuf, Weak<Mutex<Stored>>>> = Mutex::new(BTreeMap::new());

pub(crate) fn stored(path: &Path) -> Arc<Mutex<Stored>> {
   let mut every = lock(&STORED);
   every.retain(|_, stored| stored.strong_count() > 0);
   if let Some(stored) = every.get(path).and_then(Weak::upgrade) {
      return stored;
   }
   let stored = Arc::default();
   every.insert(path.to_owned(), Arc::downgrade(&stored));
   stored
}

static WRITERS: Mutex<usize> = Mutex::new(0);
static WRITTEN: Condvar = Condvar::new();

pub(crate) fn flush(wait: Duration) {
   let writers = lock(&WRITERS);
   drop(
      WRITTEN
         .wait_timeout_while(writers, wait, |writers| *writers > 0)
         .unwrap_or_else(PoisonError::into_inner),
   );
}

struct Writer(Option<Arc<Shared>>);

impl Writer {
   fn start(plugin: Arc<Shared>) -> Self {
      *lock(&WRITERS) += 1;
      Self(Some(plugin))
   }

   fn run(mut self) {
      let Some(plugin) = self.0.as_ref() else {
         return;
      };
      loop {
         let bytes = {
            let mut stored = lock(&plugin.stored);
            if !std::mem::take(&mut stored.dirty) {
               stored.writing = false;
               break;
            }
            stored
               .values
               .as_ref()
               .map(serde_json::to_vec)
               .transpose()
         };
         let written = match bytes {
            Ok(Some(bytes)) => crate::atomic_file::replace(&plugin.storage, &bytes),
            Ok(None) => Ok(()),
            Err(err) => Err(err.into()),
         };
         if let Err(err) = written {
            log::error!("[{}] storage: {err}", plugin.name);
            lock(&plugin.stored).failed = true;
         }
      }
      self.0 = None;
   }
}

impl Drop for Writer {
   fn drop(&mut self) {
      if let Some(plugin) = self.0.take() {
         lock(&plugin.stored).writing = false;
      }
      *lock(&WRITERS) -= 1;
      WRITTEN.notify_all();
   }
}

impl Guest {
   fn with_stored<R>(
      &self,
      use_values: impl FnOnce(&mut BTreeMap<String, Box<RawValue>>) -> R,
   ) -> Result<R, storage::StorageError> {
      let mut stored = lock(&self.plugin.stored);
      let values = match stored.values.take() {
         Some(values) => values,
         None => self.read_stored()?,
      };
      stored.used = Some(Instant::now());
      if !stored.watched {
         stored.watched = rest_later(&self.plugin.stored, STORED_REST);
      }
      Ok(use_values(stored.values.insert(values)))
   }

   fn read_stored(&self) -> Result<BTreeMap<String, Box<RawValue>>, storage::StorageError> {
      let bytes = match std::fs::read(&self.plugin.storage) {
         Ok(bytes) => bytes,
         Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
         Err(err) => {
            log::error!("[{}] storage: {err}", self.plugin.name);
            return Err(storage::StorageError::Disk);
         },
      };
      serde_json::from_slice(&bytes).map_err(|err| {
         log::error!("[{}] storage is not JSON: {err}", self.plugin.name);
         storage::StorageError::BadJson
      })
   }

   fn write_behind(&self) -> Result<(), storage::StorageError> {
      let (start, failed) = {
         let mut stored = lock(&self.plugin.stored);
         stored.dirty = true;
         (
            !std::mem::replace(&mut stored.writing, true),
            std::mem::take(&mut stored.failed),
         )
      };
      if start {
         let writer = Writer::start(Arc::clone(&self.plugin));
         detach(move || writer.run());
      }
      if failed {
         return Err(storage::StorageError::Disk);
      }
      Ok(())
   }
}

impl storage::Host for Guest {
   fn get(&mut self, key: String) -> Option<String> {
      self
         .with_stored(|values| values.get(&key).map(|value| value.get().to_owned()))
         .ok()
         .flatten()
   }

   fn set(&mut self, key: String, json: String) -> Result<(), storage::StorageError> {
      let value = RawValue::from_string(json).map_err(|_| storage::StorageError::BadJson)?;
      self.with_stored(|values| values.insert(key, value))?;
      self.write_behind()
   }

   fn delete(&mut self, key: String) {
      if self.with_stored(|values| values.remove(&key).is_some()) == Ok(true)
         && let Err(err) = self.write_behind()
      {
         log::error!("[{}] storage: {err:?}", self.plugin.name);
      }
   }

   fn keys(&mut self) -> Vec<String> {
      self
         .with_stored(|values| values.keys().cloned().collect())
         .unwrap_or_default()
   }

   fn put_file(&mut self, name: String, bytes: Vec<u8>) -> Result<(), storage::FileError> {
      let dir = super::files::dir_for(&self.plugin.storage);
      super::files::put(&dir, &name, &bytes).map_err(|err| {
         if err == super::files::FileError::Disk {
            log::error!("[{}] storage: could not write file {name}", self.plugin.name);
         }
         match err {
            super::files::FileError::BadName => storage::FileError::BadName,
            super::files::FileError::TooLarge => storage::FileError::TooLarge,
            super::files::FileError::Full => storage::FileError::Full,
            super::files::FileError::Disk => storage::FileError::Disk,
         }
      })
   }

   fn get_file(&mut self, name: String) -> Option<Vec<u8>> {
      super::files::get(&super::files::dir_for(&self.plugin.storage), &name)
   }

   fn remove_file(&mut self, name: String) {
      let dir = super::files::dir_for(&self.plugin.storage);
      if super::files::remove(&dir, &name) == Err(super::files::FileError::Disk) {
         log::error!("[{}] storage: could not remove file {name}", self.plugin.name);
      }
   }

   fn list_files(&mut self) -> Vec<String> {
      super::files::list(&super::files::dir_for(&self.plugin.storage))
   }
}

#[must_use]
pub fn value_of(chosen: &Chosen) -> settings::Value {
   match chosen {
      Chosen::Switch(on) => settings::Value::Switch(*on),
      Chosen::Number(number) => settings::Value::Number(*number),
      Chosen::Text(text) => settings::Value::Text(text.clone()),
      Chosen::List(_) => settings::Value::None,
   }
}

#[must_use]
pub fn setting_of(spec: &settings::Spec, chosen: Option<&Chosen>) -> Setting {
   let control = match (&spec.kind, chosen) {
      (settings::Kind::Switch(_), Some(Chosen::Switch(on))) => Control::Switch(*on),
      (settings::Kind::Switch(switch), _) => Control::Switch(switch.default),
      (settings::Kind::Text(_) | settings::Kind::Multiline(_), Some(Chosen::Text(text))) => {
         Control::Text(text.clone())
      },
      (settings::Kind::Text(default) | settings::Kind::Multiline(default), _) => {
         Control::Text(default.clone())
      },
      (settings::Kind::Secret(_), Some(Chosen::Text(text))) => Control::Secret(text.clone()),
      (settings::Kind::Secret(default), _) => Control::Secret(default.clone()),
      (settings::Kind::Select(select), chosen) => {
         let chosen = match chosen {
            Some(Chosen::Text(value))
               if select.options.iter().any(|option| option.value == *value) =>
            {
               value.clone()
            },
            _ => select.default.clone(),
         };
         Control::Select {
            options: select
               .options
               .iter()
               .map(|option| {
                  Choice {
                     value: option.value.clone(),
                     label: option.label.clone(),
                  }
               })
               .collect(),
            chosen,
         }
      },
      (settings::Kind::Number(_), Some(Chosen::Number(number))) => Control::Number(*number),
      (settings::Kind::Number(default), _) => Control::Number(*default),
      (settings::Kind::Button(_), _) => Control::Button,
   };
   Setting {
      key: spec.key.clone(),
      title: spec.title.clone(),
      description: spec.description.clone(),
      control,
      multiline: matches!(spec.kind, settings::Kind::Multiline(_)),
      ids: None,
   }
}

impl settings::Host for Guest {
   fn request_restart(&mut self) {
      crate::request_restart(&self.plugin.name);
   }

   fn cancel_restart(&mut self) {
      crate::cancel_restart(&self.plugin.name);
   }

   fn define(&mut self, specs: Vec<settings::Spec>) {
      *lock(&self.plugin.specs) = specs;
      self.sync_holds();
      crate::refresh_settings();
   }

   fn define_id_lists(&mut self, lists: Vec<settings::IdList>) {
      *lock(&self.plugin.id_lists) = lists
         .into_iter()
         .map(|list| {
            let kind = match list.kind {
               settings::IdKind::Users => crate::IdKind::Users,
               settings::IdKind::Channels => crate::IdKind::Channels,
               settings::IdKind::Servers => crate::IdKind::Servers,
               settings::IdKind::Any => crate::IdKind::Any,
            };
            (list.key, kind)
         })
         .collect();
      crate::refresh_settings();
   }

   fn get(&mut self, key: String) -> settings::Value {
      let Some(spec) = lock(&self.plugin.specs)
         .iter()
         .find(|spec| spec.key == key)
         .cloned()
      else {
         return settings::Value::None;
      };
      let chosen = lock(&self.plugin.chosen).get(&key).cloned();
      match setting_of(&spec, chosen.as_ref()).control {
         Control::Switch(on) => settings::Value::Switch(on),
         Control::Text(text) | Control::Secret(text) => settings::Value::Text(text),
         Control::Select { chosen, .. } => settings::Value::Text(chosen),
         Control::Number(number) => settings::Value::Number(number),
         Control::Multi { .. } | Control::Button | Control::Notice { .. } => settings::Value::None,
      }
   }

   fn set(&mut self, key: String, value: settings::Value) -> bool {
      let chosen = match value {
         settings::Value::Switch(on) => Chosen::Switch(on),
         settings::Value::Text(text) => Chosen::Text(text),
         settings::Value::Number(number) => Chosen::Number(number),
         settings::Value::None => return false,
      };
      let known = lock(&self.plugin.specs)
         .iter()
         .any(|spec| spec.key == key && fits(&spec.kind, &chosen));
      if !known {
         return false;
      }
      lock(&self.plugin.chosen).insert(key.clone(), chosen);
      let shared = self.plugin.clone();
      std::thread::Builder::new()
         .name("velacord-option".to_owned())
         .spawn(move || {
            let Some(chosen) = lock(&shared.chosen).get(&key).cloned() else {
               return;
            };
            crate::set_setting(&shared.name, &key, chosen);
            crate::refresh_settings();
         })
         .is_ok()
   }
}

fn fits(kind: &settings::Kind, chosen: &Chosen) -> bool {
   match (kind, chosen) {
      (settings::Kind::Switch(_), Chosen::Switch(_))
      | (
         settings::Kind::Text(_) | settings::Kind::Multiline(_) | settings::Kind::Secret(_),
         Chosen::Text(_),
      ) => true,
      (settings::Kind::Select(select), Chosen::Text(value)) => {
         select.options.iter().any(|option| option.value == *value)
      },
      (settings::Kind::Number(_), Chosen::Number(number)) => number.is_finite(),
      _ => false,
   }
}

struct Hook {
   id:      u64,
   session: Weak<Session>,
   tag:     u32,
   event:   EventId,
   filter:  gateway::Filter,
   rewrite: bool,
}

static HOOKS: Mutex<Vec<Hook>> = Mutex::new(Vec::new());
static KEPT: Mutex<Vec<Kept>> = Mutex::new(Vec::new());
pub const KEPT_EVENT: &str = "READY_SUPPLEMENTAL";
static PRESENCES: Mutex<BTreeMap<String, Box<str>>> = Mutex::new(BTreeMap::new());
static VOICES: Mutex<Voices> = Mutex::new(BTreeMap::new());
const LIST_EVENT: &str = "GUILD_MEMBER_LIST_UPDATE";
const PRESENCE_EVENT: &str = "PRESENCE_UPDATE";
const VOICE_EVENT: &str = "VOICE_STATE_UPDATE";
const READY_EVENT: &str = "READY";
const SESSIONS_EVENT: &str = "SESSIONS_REPLACE";
const PRESENCES_KEPT: usize = 2000;
const VOICES_KEPT: usize = 4000;
const LISTS_KEPT: usize = 48;
const LISTS_BYTES: usize = 24 * 1024 * 1024;

type Voices = BTreeMap<(Option<String>, String), Box<str>>;

struct Kept {
   id:    u64,
   event: EventId,
   list:  Option<String>,
   guild: Option<u64>,
   bytes: usize,
   text:  Packed,
}

#[must_use]
pub fn may_keep(name: &str) -> bool {
   matches!(
      name,
      KEPT_EVENT | LIST_EVENT | PRESENCE_EVENT | READY_EVENT | SESSIONS_EVENT | VOICE_EVENT
   )
}

#[must_use]
pub fn keeps(name: &str, json: &str) -> bool {
   match name {
      KEPT_EVENT | READY_EVENT | SESSIONS_EVENT | VOICE_EVENT => true,
      LIST_EVENT => json.contains("\"SYNC\""),
      PRESENCE_EVENT => !json.contains("\"guild_id\":\""),
      _ => false,
   }
}

fn user_key(presence: &Json) -> Option<String> {
   let user = presence.get("user").and_then(|user| user.get("id"));
   match user.or_else(|| presence.get("user_id"))? {
      Json::String(id) => Some(id.clone()),
      Json::Number(id) => Some(id.to_string()),
      _ => None,
   }
}

fn remember_presence(presence: &Json) {
   let Some(user) = user_key(presence) else {
      return;
   };
   let mut presences = lock(&PRESENCES);
   if presences.len() < PRESENCES_KEPT || presences.contains_key(&user) {
      let mut presence = presence.clone();
      if let Some(fields) = presence.as_object_mut() {
         fields.insert("user_id".to_owned(), Json::String(user.clone()));
      }
      presences.insert(user, presence.to_string().into());
   }
}

fn add_presences(ready: &mut Json, presences: &BTreeMap<String, Box<str>>) {
   if presences.is_empty() {
      return;
   }
   let Some(friends) = ready
      .get_mut("merged_presences")
      .and_then(|merged| merged.get_mut("friends"))
      .and_then(Json::as_array_mut)
   else {
      return;
   };
   friends.retain(|friend| user_key(friend).is_none_or(|user| !presences.contains_key(&user)));
   friends.extend(presences.values().filter_map(|text| serde_json::from_str(text).ok()));
}

fn id_text(json: &Json, key: &str) -> Option<String> {
   match json.get(key)? {
      Json::String(id) => Some(id.clone()),
      Json::Number(id) => Some(id.to_string()),
      _ => None,
   }
}

fn remember_voice(voices: &mut Voices, state: &Json) {
   let Some(user) = user_key(state) else {
      return;
   };
   let key = (id_text(state, "guild_id"), user);
   if voices.len() < VOICES_KEPT || voices.contains_key(&key) {
      let left = id_text(state, "channel_id").is_none();
      let text = if left { String::new() } else { state.to_string() };
      voices.insert(key, text.into());
   }
}

fn add_voices(ready: &mut Json, voices: &Voices) {
   if voices.is_empty() {
      return;
   }
   let mut newest = BTreeMap::<Option<String>, Vec<Json>>::new();
   for ((guild, _), text) in voices {
      let states = newest.entry(guild.clone()).or_default();
      if let Ok(state) = serde_json::from_str::<Json>(text)
         && id_text(&state, "channel_id").is_some()
      {
         states.push(state);
      }
   }
   let calls = newest.remove(&None).unwrap_or_default();
   let Some(guilds) = ready.get_mut("guilds").and_then(Json::as_array_mut) else {
      return;
   };
   for guild in guilds.iter_mut() {
      let id = id_text(guild, "id");
      let Some(fresh) = newest.remove(&id) else {
         continue;
      };
      let Some(fields) = guild.as_object_mut() else {
         continue;
      };
      let states = fields
         .entry("voice_states")
         .or_insert_with(|| Json::Array(Vec::new()));
      if let Some(states) = states.as_array_mut() {
         states.retain(|state| {
            user_key(state).is_none_or(|user| !voices.contains_key(&(id.clone(), user)))
         });
         states.extend(fresh);
      }
   }
   guilds.extend(newest.into_iter().filter(|(_, states)| !states.is_empty()).map(|(id, states)| {
      serde_json::json!({ "id": id, "voice_states": states })
   }));
   if !calls.is_empty()
      && let Some(fields) = ready.as_object_mut()
   {
      fields.insert("voice_states".to_owned(), Json::Array(calls));
   }
}

fn bring_up_to_date(ready: &mut Json) {
   add_presences(ready, &lock(&PRESENCES));
   add_voices(ready, &lock(&VOICES));
}

#[derive(Debug, PartialEq, Eq)]
struct Synced {
   list:  String,
   guild: Option<u64>,
}

fn synced_list(json: &str) -> Option<Synced> {
   #[derive(serde::Deserialize)]
   struct Update {
      #[serde(default)]
      guild_id: Json,
      #[serde(default)]
      id:       Json,
      ops:      Vec<Op>,
   }
   #[derive(serde::Deserialize)]
   struct Op {
      #[serde(default)]
      op:    Json,
      #[serde(default)]
      range: Json,
   }
   let update = serde_json::from_str::<Update>(json).ok()?;
   let ranges = update
      .ops
      .iter()
      .filter(|op| op.op.as_str() == Some("SYNC"))
      .map(|op| op.range.to_string())
      .collect::<Vec<String>>();
   if ranges.is_empty() {
      return None;
   }
   Some(Synced {
      list:  format!("{}/{}/{}", update.guild_id, update.id, ranges.join(",")),
      guild: snowflake(Some(&update.guild_id)),
   })
}

fn ready_sessions(ready: &str) -> Option<Json> {
   #[derive(serde::Deserialize)]
   struct Ready {
      sessions: Json,
   }
   serde_json::from_str::<Ready>(ready)
      .ok()
      .map(|ready| ready.sessions)
      .filter(Json::is_array)
}

#[must_use]
pub fn own_sessions() -> Option<Json> {
   let event = crate::gateway::event(SESSIONS_EVENT)?;
   let text = lock(&KEPT)
      .iter()
      .find(|kept| kept.event == event)
      .map(|kept| kept.text.clone())?;
   text.parse()
}

fn store_ready(json: &str) {
   if let Some(event) = crate::gateway::event(SESSIONS_EVENT)
      && let Some(sessions) = ready_sessions(json)
   {
      store_newest(event, &sessions.to_string());
   }
}

fn store_newest(event: EventId, json: &str) {
   let kept = Kept::new(event, None, json);
   let id = kept.id;
   {
      let mut every = lock(&KEPT);
      every.retain(|kept| kept.event != event);
      every.push(kept);
   }
   pack_later(id);
}

fn store_list(event: EventId, synced: Synced, json: &str) {
   let kept = Kept::new(event, Some(synced), json);
   let id = kept.id;
   {
      let mut every = lock(&KEPT);
      every.retain(|old| old.list != kept.list);
      every.push(kept);
      loop {
         let lists = every.iter().filter(|kept| kept.list.is_some());
         let (count, total) = lists.fold((0, 0), |(count, total), kept| {
            (count + 1, total + kept.bytes)
         });
         if count <= LISTS_KEPT && total <= LISTS_BYTES {
            break;
         }
         let Some(oldest) = every.iter().position(|kept| kept.list.is_some()) else {
            break;
         };
         every.remove(oldest);
      }
   }
   pack_later(id);
}

impl Kept {
   fn new(event: EventId, synced: Option<Synced>, json: &str) -> Self {
      let (list, guild) = synced.map_or((None, None), |synced| (Some(synced.list), synced.guild));
      Self {
         id: next_id(),
         event,
         list,
         guild,
         bytes: json.len(),
         text: Packed::plain(json),
      }
   }

   fn may_match(&self, filter: &gateway::Filter) -> bool {
      self.list.is_none() || list_fits(filter, self.guild)
   }
}

fn list_fits(filter: &gateway::Filter, guild: Option<u64>) -> bool {
   filter.guild.is_none_or(|wanted| guild == Some(wanted))
}

fn pack_later(id: u64) {
   let Some(text) = lock(&KEPT)
      .iter()
      .find(|kept| kept.id == id && kept.text.worth_packing())
      .map(|kept| kept.text.clone())
   else {
      return;
   };
   detach(move || {
      let Some(small) = text.pack() else {
         return;
      };
      if let Some(kept) = lock(&KEPT).iter_mut().find(|kept| kept.id == id) {
         kept.text = small;
      }
   });
}

fn store(event: EventId, name: &str, json: &str, parsed: impl FnOnce() -> Option<Json>) -> bool {
   match name {
      SESSIONS_EVENT => {
         store_newest(event, json);
         false
      },
      PRESENCE_EVENT => {
         if let Some(presence) = parsed() {
            remember_presence(&presence);
         }
         false
      },
      VOICE_EVENT => {
         if let Some(state) = parsed() {
            remember_voice(&mut lock(&VOICES), &state);
         }
         false
      },
      KEPT_EVENT => {
         lock(&PRESENCES).clear();
         lock(&VOICES).clear();
         store_newest(event, json);
         true
      },
      _ => {
         let Some(synced) = synced_list(json) else {
            return false;
         };
         store_list(event, synced, json);
         true
      },
   }
}

fn read_kept(event: EventId, filter: &gateway::Filter, known: &[u64]) -> Vec<(u64, Json)> {
   let texts = lock(&KEPT)
      .iter()
      .filter(|kept| kept.event == event && kept.may_match(filter) && !known.contains(&kept.id))
      .map(|kept| (kept.id, kept.text.clone()))
      .collect::<Vec<_>>();
   texts
      .into_iter()
      .filter_map(|(id, text)| Some((id, text.parse()?)))
      .filter(|(_, json)| matches(filter, json))
      .collect()
}

pub struct Subscription {
   id:    u64,
   event: EventId,
}

impl Drop for Subscription {
   fn drop(&mut self) {
      let mut hooks = lock(&HOOKS);
      hooks.retain(|hook| hook.id != self.id);
      if !hooks.iter().any(|hook| hook.event == self.event) {
         crate::gateway::uninstall(self.event, Owner::Wasm);
      }
   }
}

impl Guest {
   fn hook(
      &mut self,
      tag: u32,
      name: &str,
      filter: gateway::Filter,
      rewrite: bool,
   ) -> Result<Resource<Subscription>, gateway::GatewayError> {
      let event = crate::gateway::event(name).ok_or(gateway::GatewayError::NotInThisBuild)?;
      let id = next_id();
      let mut kept = if rewrite {
         Vec::new()
      } else {
         read_kept(event, &filter, &[])
      };
      lock(&HOOKS).push(Hook {
         id,
         session: self.session.clone(),
         tag,
         event,
         filter,
         rewrite,
      });
      if !rewrite {
         let known = kept.iter().map(|(id, _)| *id).collect::<Vec<_>>();
         let newer = read_kept(event, &filter, &known);
         let held = lock(&KEPT).iter().map(|kept| kept.id).collect::<Vec<_>>();
         kept.retain(|(id, _)| held.contains(id));
         kept.extend(newer);
      }
      if name == KEPT_EVENT {
         for (_, ready) in &mut kept {
            bring_up_to_date(ready);
         }
      }
      crate::gateway::install(event, Owner::Wasm);
      if !kept.is_empty() {
         log::info!("gateway: replayed {} {name} to a late plugin", kept.len());
      }
      for (_, json) in kept {
         deliver(name, &Doc::shared(json), vec![(self.session.clone(), tag)]);
      }
      self
         .table
         .push(Subscription { id, event })
         .map_err(|_| gateway::GatewayError::NotInThisBuild)
   }
}

impl gateway::Host for Guest {
   fn subscribe(
      &mut self,
      tag: u32,
      event: String,
      filter: gateway::Filter,
   ) -> Result<Resource<Subscription>, gateway::GatewayError> {
      self.hook(tag, &event, filter, false)
   }
}

impl gateway::HostSubscription for Guest {
   fn drop(&mut self, subscription: Resource<Subscription>) -> wasmtime::Result<()> {
      self.table.delete(subscription)?;
      Ok(())
   }
}

impl rewrite::Host for Guest {
   fn intercept(
      &mut self,
      tag: u32,
      event: String,
      filter: gateway::Filter,
   ) -> Result<Resource<Subscription>, gateway::GatewayError> {
      self.hook(tag, &event, filter, true)
   }

   fn set_content(
      &mut self,
      payload: Resource<Payload>,
      text: String,
   ) -> Result<(), gateway::GatewayError> {
      let payload = self
         .table
         .get(&payload)
         .map_err(|_| gateway::GatewayError::TooLate)?;
      if !payload.lease.writable() {
         return Err(gateway::GatewayError::TooLate);
      }
      let mut event = lock(payload.lease.doc());
      let Some(object) = event.parsed.as_object_mut() else {
         return Err(gateway::GatewayError::BadJson);
      };
      object.insert("content".to_owned(), Json::String(text));
      event.changed = true;
      drop(event);
      Ok(())
   }

   fn set_raw_json(
      &mut self,
      payload: Resource<Payload>,
      json: String,
   ) -> Result<(), gateway::GatewayError> {
      let parsed =
         serde_json::from_str::<Json>(&json).map_err(|_| gateway::GatewayError::BadJson)?;
      let payload = self
         .table
         .get(&payload)
         .map_err(|_| gateway::GatewayError::TooLate)?;
      if !payload.lease.writable() {
         return Err(gateway::GatewayError::TooLate);
      }
      let mut event = lock(payload.lease.doc());
      event.parsed = parsed;
      event.changed = true;
      drop(event);
      Ok(())
   }

   fn enqueue(&mut self, event: String, json: String) -> Result<(), gateway::GatewayError> {
      let id = crate::gateway::event(&event).ok_or(gateway::GatewayError::NotInThisBuild)?;
      serde_json::from_str::<Json>(&json).map_err(|_| gateway::GatewayError::BadJson)?;
      let links = Links::scan(&json);
      if self.plugin.permissions.foreign(&links, |_| false).is_some() {
         return Err(gateway::GatewayError::Refused);
      }
      let only = event.starts_with("CHANNEL_").then(crate::account::current_user).flatten();
      crate::gateway::enqueue_for(id, json, only);
      Ok(())
   }

   fn enqueue_update(&mut self, message: Resource<Entity>) -> Result<(), gateway::GatewayError> {
      let json = self
         .table
         .get(&message)
         .ok()
         .and_then(Entity::to_json)
         .ok_or(gateway::GatewayError::TooLate)?;
      self.enqueue("MESSAGE_UPDATE".to_owned(), json)
   }
}

pub struct Payload {
   lease: Lease,
   name:  String,
}

impl gateway::HostPayload for Guest {
   fn event(&mut self, payload: Resource<Payload>) -> String {
      self
         .table
         .get(&payload)
         .map_or_else(|_| String::new(), |payload| payload.name.clone())
   }

   fn id(&mut self, payload: Resource<Payload>) -> Option<u64> {
      self.field(&payload, |json| snowflake(json.get("id")))
   }

   fn channel(&mut self, payload: Resource<Payload>) -> Option<u64> {
      self.field(&payload, |json| snowflake(json.get("channel_id")))
   }

   fn guild(&mut self, payload: Resource<Payload>) -> Option<u64> {
      self.field(&payload, |json| snowflake(json.get("guild_id")))
   }

   fn author(&mut self, payload: Resource<Payload>) -> Option<u64> {
      self.field(&payload, |json| snowflake(json.get("author")?.get("id")))
   }

   fn content(&mut self, payload: Resource<Payload>) -> Option<String> {
      self.field(&payload, |json| {
         json.get("content")?.as_str().map(str::to_owned)
      })
   }

   fn message(&mut self, payload: Resource<Payload>) -> Option<Resource<Entity>> {
      let message = self.table.get(&payload).ok().and_then(|payload| {
         matches!(payload.name.as_str(), "MESSAGE_CREATE" | "MESSAGE_UPDATE")
            .then(|| payload.lease.root())
      });
      self.give_one(message)
   }

   fn channels(&mut self, payload: Resource<Payload>) -> Vec<Resource<Entity>> {
      let channels = self.table.get(&payload).map_or_else(
         |_| Vec::new(),
         |payload| entities::channels(&payload.lease.root(), &payload.name),
      );
      self.give(channels)
   }

   fn json(&mut self, payload: Resource<Payload>) -> wasmtime::Result<Resource<Entity>> {
      let root = self.table.get(&payload)?.lease.root();
      Ok(self.table.push(root)?)
   }

   fn drop(&mut self, payload: Resource<Payload>) -> wasmtime::Result<()> {
      self.table.delete(payload)?;
      Ok(())
   }
}

impl Guest {
   fn field<R>(
      &self,
      payload: &Resource<Payload>,
      read: impl FnOnce(&Json) -> Option<R>,
   ) -> Option<R> {
      let payload = self.table.get(payload).ok()?;
      read(&lock(payload.lease.doc()).parsed)
   }
}

fn matches(filter: &gateway::Filter, json: &Json) -> bool {
   let wants = |want: Option<u64>, got: Option<u64>| want.is_none_or(|want| Some(want) == got);
   wants(filter.channel, snowflake(json.get("channel_id")))
      && wants(filter.guild, snowflake(json.get("guild_id")))
      && wants(
         filter.author,
         snowflake(json.get("author").and_then(|author| author.get("id"))),
      )
}

fn hooked(event: EventId, rewrite: bool) -> bool {
   lock(&HOOKS)
      .iter()
      .any(|hook| hook.event == event && hook.rewrite == rewrite)
}

fn hooks_for(event: EventId, rewrite: bool, json: &Json) -> Vec<(Weak<Session>, u32)> {
   lock(&HOOKS)
      .iter()
      .filter(|hook| hook.event == event && hook.rewrite == rewrite && matches(&hook.filter, json))
      .map(|hook| (hook.session.clone(), hook.tag))
      .collect()
}

#[derive(Default)]
struct Vouched(Option<Links>);

impl Vouched {
   fn gateway_added(
      &mut self,
      permissions: &Permissions,
      before: &str,
      after: &str,
   ) -> Option<UrlHost> {
      self.added(permissions, || Links::in_payload(before), after)
   }

   fn added(
      &mut self,
      permissions: &Permissions,
      before: impl FnOnce() -> Links,
      after: &str,
   ) -> Option<UrlHost> {
      if permissions.points_anywhere() {
         self.0 = None;
         return None;
      }
      let vouched = self.0.get_or_insert_with(before);
      let proposed = Links::scan(after);
      let host = permissions.added(vouched, &proposed, seen);
      if host.is_none() {
         self.0 = Some(proposed);
      }
      host
   }
}

pub struct Parsed(Arc<Mutex<Doc>>);

pub enum Rewritten {
   Dropped,
   Kept(Option<Parsed>),
   Replaced(String, Option<Parsed>),
}

#[must_use]
pub fn before(event: EventId, name: &str, json: &str) -> Rewritten {
   if !hooked(event, true) {
      return Rewritten::Kept(None);
   }
   let Ok(parsed) = serde_json::from_str::<Json>(json) else {
      return Rewritten::Kept(None);
   };
   let hooks = hooks_for(event, true, &parsed);
   let mut current = Doc::shared(parsed);
   let mut accepted = None::<String>;
   let mut vouched = Vouched::default();
   let mut edited = false;
   let mut dropped = false;
   let removal = matches!(name, "MESSAGE_DELETE" | "MESSAGE_DELETE_BULK");
   for (session, tag) in hooks {
      let Some(session) = session.upgrade() else {
         continue;
      };
      if Arc::get_mut(&mut current).is_none() {
         let snapshot = lock(&current).parsed.clone();
         current = Doc::shared(snapshot);
      }
      lock(&current).changed = false;
      let lease = Lease::new(&current, true);
      let verdict = session.blocking(async |accessor, exports| {
         let Some(handler) = exports.rewrite.as_ref() else {
            return Ok(Verdict::Keep);
         };
         let payload = accessor.with(|mut access| {
            access.get().table.push(Payload {
               lease: lease.clone(),
               name: name.to_owned(),
            })
         })?;
         let borrowed = Resource::new_borrow(payload.rep());
         let verdict = handler.call_on_event(accessor, tag, borrowed).await;
         accessor.with(|mut access| access.get().table.delete(payload))?;
         verdict
      });
      lease.end();
      let mut doc = lock(&current);
      if dropped || matches!(verdict, Some(Verdict::Drop)) {
         if !removal {
            return Rewritten::Dropped;
         }
         dropped = true;
         if doc.changed
            && let Ok(tree) = serde_json::from_str(accepted.as_deref().unwrap_or(json))
         {
            doc.parsed = tree;
         }
         continue;
      }
      if !doc.changed {
         continue;
      }
      edited = true;
      let before = accepted.as_deref().unwrap_or(json);
      if verdict.is_some() {
         match written(&doc.parsed) {
            None => log::warn!("[{}] dropped a rewrite nested too deep", session.shared.name),
            Some(text) => {
               let Some(host) = vouched.gateway_added(&session.shared.permissions, before, &text)
               else {
                  accepted = Some(text);
                  continue;
               };
               log::warn!("[{}] dropped a rewrite adding {host:?}", session.shared.name);
            },
         }
      }
      let Ok(tree) = serde_json::from_str(before) else {
         let Some(text) = accepted else {
            return Rewritten::Kept(None);
         };
         return Rewritten::Replaced(text, None);
      };
      doc.parsed = tree;
   }
   if dropped {
      return Rewritten::Dropped;
   }
   let parsed = Some(Parsed(Arc::clone(&current)));
   match accepted {
      Some(text) => Rewritten::Replaced(text, parsed),
      None if edited => Rewritten::Replaced(lock(&current).parsed.to_string(), parsed),
      None => Rewritten::Kept(parsed),
   }
}

fn written(json: &Json) -> Option<String> {
   use std::io::{
      self,
      Write,
   };

   struct Nesting<'a> {
      depth:   usize,
      deepest: &'a mut usize,
   }
   impl Nesting<'_> {
      fn open<W: ?Sized + Write>(&mut self, out: &mut W, mark: &[u8]) -> io::Result<()> {
         self.depth += 1;
         *self.deepest = (*self.deepest).max(self.depth);
         out.write_all(mark)
      }
      fn close<W: ?Sized + Write>(&mut self, out: &mut W, mark: &[u8]) -> io::Result<()> {
         self.depth -= 1;
         out.write_all(mark)
      }
   }
   impl serde_json::ser::Formatter for Nesting<'_> {
      fn begin_array<W: ?Sized + Write>(&mut self, out: &mut W) -> io::Result<()> {
         self.open(out, b"[")
      }
      fn end_array<W: ?Sized + Write>(&mut self, out: &mut W) -> io::Result<()> {
         self.close(out, b"]")
      }
      fn begin_object<W: ?Sized + Write>(&mut self, out: &mut W) -> io::Result<()> {
         self.open(out, b"{")
      }
      fn end_object<W: ?Sized + Write>(&mut self, out: &mut W) -> io::Result<()> {
         self.close(out, b"}")
      }
   }
   let mut text = Vec::new();
   let mut deepest = 0;
   let nesting = Nesting {
      depth:   0,
      deepest: &mut deepest,
   };
   serde::Serialize::serialize(
      json,
      &mut serde_json::Serializer::with_formatter(&mut text, nesting),
   )
   .ok()?;
   (deepest < 128).then_some(())?;
   String::from_utf8(text).ok()
}

pub fn after(event: EventId, name: &str, json: &str, parsed: Option<Parsed>) {
   let keep = name != READY_EVENT && keeps(name, json);
   if name == READY_EVENT {
      store_ready(json);
   }
   let hooked = hooked(event, false);
   if !keep && !hooked {
      return;
   }
   if !hooked {
      hold(event, name, json);
      return;
   }
   let current = if let Some(Parsed(current)) = parsed {
      current
   } else {
      let Ok(parsed) = serde_json::from_str::<Json>(json) else {
         return;
      };
      Doc::shared(parsed)
   };
   if keep && store(event, name, json, || Some(lock(&current).parsed.clone())) {
      log::info!("gateway: kept {name} ({} bytes) for late plugins", json.len());
   }
   let hooks = hooks_for(event, false, &lock(&current).parsed);
   deliver(name, &current, hooks);
}

pub fn keep(event: EventId, name: &str, json: &str) {
   if name == READY_EVENT {
      store_ready(json);
      return;
   }
   if keeps(name, json) {
      hold(event, name, json);
   }
}

fn hold(event: EventId, name: &str, json: &str) {
   if store(event, name, json, || serde_json::from_str(json).ok()) {
      log::info!("gateway: kept {name} ({} bytes), no plugin uses it right now", json.len());
   }
}

fn deliver(name: &str, current: &Arc<Mutex<Doc>>, hooks: Vec<(Weak<Session>, u32)>) {
   for (session, tag) in hooks {
      let Some(session) = session.upgrade() else {
         continue;
      };
      let lease = Lease::new(current, false);
      let name = name.to_owned();
      session.run(Box::new(move |accessor, exports| {
         Box::pin(async move {
            let Some(handler) = exports.gateway.as_ref() else {
               return Ok(());
            };
            let payload = accessor.with(|mut access| {
               access.get().table.push(Payload {
                  lease: lease.clone(),
                  name,
               })
            })?;
            let borrowed = Resource::new_borrow(payload.rep());
            let outcome = handler.call_on_event(accessor, tag, borrowed).await;
            accessor.with(|mut access| access.get().table.delete(payload))?;
            lease.end();
            outcome
         })
      }));
   }
}

struct Outgoing {
   id:      u64,
   session: Weak<Session>,
   tag:     u32,
}

static SENDS: Mutex<Vec<Outgoing>> = Mutex::new(Vec::new());

pub struct SendHook {
   id: u64,
}

impl Drop for SendHook {
   fn drop(&mut self) {
      lock(&SENDS).retain(|send| send.id != self.id);
   }
}

impl messages::Host for Guest {
   fn hook_send(&mut self, tag: u32) -> wasmtime::Result<Resource<SendHook>> {
      let id = next_id();
      lock(&SENDS).push(Outgoing {
         id,
         session: self.session.clone(),
         tag,
      });
      Ok(self.table.push(SendHook { id })?)
   }

   fn hook_emoji_picks(&mut self, tag: u32) -> wasmtime::Result<Resource<PickHook>> {
      self.hook_picks(Picker::Emoji, tag)
   }

   fn hook_sticker_picks(&mut self, tag: u32) -> wasmtime::Result<Resource<PickHook>> {
      self.hook_picks(Picker::Sticker, tag)
   }
}

impl messages::HostSendHook for Guest {
   fn drop(&mut self, hook: Resource<SendHook>) -> wasmtime::Result<()> {
      self.table.delete(hook)?;
      Ok(())
   }
}

#[must_use]
pub fn intercepts_sends() -> bool {
   !lock(&SENDS).is_empty()
}

#[must_use]
pub fn on_send(text: String, channel: Option<&str>) -> Option<String> {
   let sends = lock(&SENDS)
      .iter()
      .map(|send| (send.session.clone(), send.tag))
      .collect::<Vec<_>>();
   if sends.is_empty() {
      return Some(text);
   }
   let place = super::commands::place(channel.and_then(|channel| channel.parse().ok()));
   let mut current = text;
   for (session, tag) in sends {
      let Some(session) = session.upgrade() else {
         continue;
      };
      let input = current.clone();
      let started = Instant::now();
      let verdict = session.blocking(async |accessor, exports| {
         let Some(handler) = exports.messages.as_ref() else {
            return Ok(SendVerdict::Keep);
         };
         handler.call_on_send(accessor, tag, input, place).await
      });
      delays::note(Step::Sending, &session.shared.name, started.elapsed());
      match verdict {
         Some(SendVerdict::Drop) => return None,
         Some(SendVerdict::Replace(text)) => {
            let (before, after) = (Links::scan(&current), Links::scan(&text));
            if let Some(host) = session.shared.permissions.added(&before, &after, |_| false) {
               log::warn!("[{}] dropped a send rewrite adding {host:?}", session.shared.name);
               continue;
            }
            current = text;
         },
         Some(SendVerdict::Keep) | None => {},
      }
   }
   Some(current)
}

pub struct GatewaySendHook {
   id: u64,
}

impl Drop for GatewaySendHook {
   fn drop(&mut self) {
      crate::gateway::unregister_send_hook(self.id);
   }
}

impl gateway_send::Host for Guest {
   fn intercept(
      &mut self,
      tag: u32,
      op: u32,
   ) -> wasmtime::Result<Result<Resource<GatewaySendHook>, gateway_send::SendError>> {
      let handler = SendHandler::Wasm {
         session: self.session.clone(),
         tag,
      };
      let Some(id) = crate::gateway::register_send_hook(&self.plugin.name, op, handler) else {
         return Ok(Err(gateway_send::SendError::Refused));
      };
      Ok(Ok(self.table.push(GatewaySendHook { id })?))
   }

   fn resend_voice_state(&mut self) -> Result<(), gateway_send::SendError> {
      crate::platform()
         .filter(|platform| platform.resend_voice_state())
         .map(|_| ())
         .ok_or(gateway_send::SendError::Refused)
   }

   fn resend_presence(&mut self) -> Result<(), gateway_send::SendError> {
      crate::platform()
         .filter(|platform| platform.resend_presence())
         .map(|_| ())
         .ok_or(gateway_send::SendError::Refused)
   }
}

impl gateway_send::HostSendHook for Guest {
   fn drop(&mut self, hook: Resource<GatewaySendHook>) -> wasmtime::Result<()> {
      self.table.delete(hook)?;
      Ok(())
   }
}

#[must_use]
pub(crate) fn intercept_gateway_send(hooks: &[WasmSend], op: u32, frame: &str) -> SendAction {
   let Ok(mut fields) = serde_json::from_str::<BTreeMap<String, Box<RawValue>>>(frame) else {
      return SendAction::Pass;
   };
   let mut changed = false;
   for hook in hooks {
      let Some(session) = hook.session.upgrade() else {
         continue;
      };
      if !crate::gateway::send_hook_registered(hook.id) {
         continue;
      }
      let d = fields.get("d").map_or("null", |d| d.get()).to_owned();
      let verdict = session.blocking(async |accessor, exports| {
         let Some(handler) = exports.gateway_send.as_ref() else {
            return Ok(FrameVerdict::Keep);
         };
         handler.call_on_send(accessor, hook.tag, op, d).await
      });
      match verdict {
         Some(FrameVerdict::Drop) => return SendAction::Drop,
         Some(FrameVerdict::Replace(d)) => {
            let Ok(d) = RawValue::from_string(d) else {
               log::warn!("[{}] a gateway send hook's `d` is not JSON, frame kept", hook.plugin);
               continue;
            };
            changed |= fields.get("d").is_none_or(|current| current.get() != d.get());
            fields.insert("d".to_owned(), d);
         },
         Some(FrameVerdict::Keep) | None => {},
      }
   }
   if !changed {
      return SendAction::Pass;
   }
   serde_json::to_string(&fields).map_or(SendAction::Pass, SendAction::Replace)
}

fn private(path: &str) -> bool {
   ["/auth/", "/oauth2/"]
      .iter()
      .any(|prefix| path.starts_with(prefix))
}

struct Watch {
   id:       u64,
   session:  Weak<Session>,
   tag:      u32,
   writes:   bool,
   endpoint: discord::Endpoint,
}

static WATCHES: Mutex<Vec<Watch>> = Mutex::new(Vec::new());

pub struct Interceptor {
   id:       u64,
   requests: bool,
}

impl Drop for Interceptor {
   fn drop(&mut self) {
      lock(&WATCHES).retain(|watch| watch.id != self.id);
      if self.requests {
         crate::discord::remove_request_hook(self.id);
      } else {
         crate::discord::remove_response_hook(self.id);
      }
   }
}

const fn method_name(method: discord::Method) -> &'static str {
   match method {
      discord::Method::Get => "GET",
      discord::Method::Post => "POST",
      discord::Method::Put => "PUT",
      discord::Method::Patch => "PATCH",
      discord::Method::Delete => "DELETE",
   }
}

fn method_of(name: &str) -> Option<discord::Method> {
   match name.to_ascii_uppercase().as_str() {
      "GET" => Some(discord::Method::Get),
      "POST" => Some(discord::Method::Post),
      "PUT" => Some(discord::Method::Put),
      "PATCH" => Some(discord::Method::Patch),
      "DELETE" => Some(discord::Method::Delete),
      _ => None,
   }
}

impl Guest {
   fn watch(
      &mut self,
      tag: u32,
      route: discord::Route,
      requests: bool,
      writes: bool,
   ) -> wasmtime::Result<Resource<Interceptor>> {
      let id = next_id();
      let permissions = Arc::clone(&self.plugin.permissions);
      match endpoint::filter(route.method.map(method_name), &route.endpoint) {
         Some(filter) if requests => {
            crate::discord::add_request_hook(id, self.plugin.name.clone(), filter, permissions);
         },
         Some(filter) => {
            let needs = if writes {
               Permission::DiscordWrite
            } else {
               Permission::DiscordRead
            };
            crate::discord::add_response_hook(
               id,
               self.plugin.name.clone(),
               filter,
               permissions,
               needs,
            );
         },
         None => {
            log::info!("[{}] no endpoint {:?} in this build", self.plugin.name, route.endpoint);
         },
      }
      lock(&WATCHES).push(Watch {
         id,
         session: self.session.clone(),
         tag,
         writes,
         endpoint: route.endpoint,
      });
      Ok(self.table.push(Interceptor { id, requests })?)
   }
}

impl discord::Host for Guest {
   fn observe(
      &mut self,
      tag: u32,
      route: discord::Route,
   ) -> wasmtime::Result<Resource<Interceptor>> {
      self.watch(tag, route, false, false)
   }
}

impl discord::HostInterceptor for Guest {
   fn drop(&mut self, interceptor: Resource<Interceptor>) -> wasmtime::Result<()> {
      self.table.delete(interceptor)?;
      Ok(())
   }
}

impl discord_write::Host for Guest {
   fn respond_locally(&mut self, status: u16, body: String) {
      if self.plugin.permissions.foreign(&Links::scan(&body), |_| false).is_some() {
         log::warn!("[{}] refused a local answer with a foreign link", self.plugin.name);
         return;
      }
      *lock(&self.plugin.answer) = Some((status, body.into_bytes()));
   }

   fn intercept_requests(
      &mut self,
      tag: u32,
      route: discord::Route,
   ) -> wasmtime::Result<Resource<Interceptor>> {
      self.watch(tag, route, true, true)
   }

   fn intercept_responses(
      &mut self,
      tag: u32,
      route: discord::Route,
   ) -> wasmtime::Result<Resource<Interceptor>> {
      self.watch(tag, route, false, true)
   }
}

pub(crate) fn owner<T>(accessor: &Accessor<T, HasSelf<Guest>>) -> Arc<Shared> {
   accessor.with(|mut access| Arc::clone(&access.get().plugin))
}

async fn api(
   plugin: &Arc<Shared>,
   method: &'static str,
   path: String,
   body: Option<String>,
) -> Result<discord::Response, discord::RequestError> {
   let headers = body
      .is_some()
      .then(|| ("Content-Type".to_owned(), "application/json".to_owned()))
      .into_iter()
      .collect();
   api_bytes(plugin, method, path, headers, body.map_or_default(String::into_bytes)).await
}

fn header_safe(text: &str) -> bool {
   !text.contains(['"', '\r', '\n'])
}

fn multipart(request: &discord_write::UploadRequest) -> Option<(String, Vec<u8>)> {
   let mut named = request
      .fields
      .iter()
      .map(|(name, _)| name.as_str())
      .chain([
         request.file_field.as_str(),
         request.file_name.as_str(),
         request.file_type.as_str(),
      ]);
   if !named.all(header_safe) {
      return None;
   }
   let clashes = |boundary: &str| {
      let marker = boundary.as_bytes();
      request.file.windows(marker.len()).any(|window| window == marker)
         || request.fields.iter().any(|(_, value)| value.contains(boundary))
   };
   let boundary = (0u32..)
      .map(|attempt| format!("velacord-upload-{attempt:08x}"))
      .find(|boundary| !clashes(boundary))?;
   let mut body = Vec::with_capacity(request.file.len() + 512);
   for (name, value) in &request.fields {
      body.extend_from_slice(
         format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n"
         )
         .as_bytes(),
      );
   }
   body.extend_from_slice(
      format!(
         "--{boundary}\r\nContent-Disposition: form-data; name=\"{}\"; filename=\"{}\"\r\n\
          Content-Type: {}\r\n\r\n",
         request.file_field, request.file_name, request.file_type
      )
      .as_bytes(),
   );
   body.extend_from_slice(&request.file);
   body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
   Some((format!("multipart/form-data; boundary={boundary}"), body))
}

async fn api_bytes(
   plugin: &Arc<Shared>,
   method: &'static str,
   path: String,
   headers: Vec<(String, String)>,
   body: Vec<u8>,
) -> Result<discord::Response, discord::RequestError> {
   if !path.starts_with('/') {
      return Err(discord::RequestError::BadPath);
   }
   let sent = off_thread(plugin, move || {
      let platform = crate::platform().ok_or(discord::RequestError::NoSessionYet)?;
      platform
         .discord(method, &path, headers, body)
         .map_err(|err| {
            match err {
               crate::discord::DiscordError::NoSession => discord::RequestError::NoSessionYet,
               crate::discord::DiscordError::Path { .. } => discord::RequestError::BadPath,
               _ => discord::RequestError::Network,
            }
         })
   })
   .await
   .ok_or(discord::RequestError::Network)??;
   let body = String::from_utf8_lossy(&sent.body).into_owned();
   if method == "GET" && (200..300).contains(&sent.status) {
      remember(&Links::scan(&body));
   }
   Ok(discord::Response {
      status: u16::try_from(sent.status).unwrap_or(0),
      body,
   })
}

impl From<crate::favorites::FavoritesError> for discord::FavoritesError {
   fn from(err: crate::favorites::FavoritesError) -> Self {
      match err {
         crate::favorites::FavoritesError::NoSession => Self::NoSessionYet,
         crate::favorites::FavoritesError::Network => Self::Network,
         crate::favorites::FavoritesError::Unreadable => Self::Unreadable,
      }
   }
}

impl<T: Send> discord::HostWithStore<T> for HasSelf<Guest> {
   async fn get(
      accessor: &Accessor<T, Self>,
      path: String,
   ) -> Result<discord::Response, discord::RequestError> {
      api(&owner(accessor), "GET", path, None).await
   }

   async fn favorite_gifs(
      accessor: &Accessor<T, Self>,
   ) -> Result<Vec<discord::FavoriteGif>, discord::FavoritesError> {
      off_thread(&owner(accessor), || {
         let gifs = crate::favorites::favorite_gifs()?;
         Ok(gifs
            .into_iter()
            .map(|gif| {
               discord::FavoriteGif {
                  url:    gif.url,
                  src:    gif.src,
                  width:  gif.width,
                  height: gif.height,
               }
            })
            .collect())
      })
      .await
      .ok_or(discord::FavoritesError::Network)?
   }
}

impl<T: Send> discord_write::HostWithStore<T> for HasSelf<Guest> {
   async fn send(
      accessor: &Accessor<T, Self>,
      request: discord_write::Write,
   ) -> Result<discord::Response, discord::RequestError> {
      let method = match request.method {
         discord_write::WriteMethod::Post => "POST",
         discord_write::WriteMethod::Put => "PUT",
         discord_write::WriteMethod::Patch => "PATCH",
         discord_write::WriteMethod::Delete => "DELETE",
      };
      api(&owner(accessor), method, request.path, request.body).await
   }

   async fn upload(
      accessor: &Accessor<T, Self>,
      request: discord_write::UploadRequest,
   ) -> Result<discord::Response, discord::RequestError> {
      let (content_type, body) = multipart(&request).ok_or(discord::RequestError::BadPath)?;
      let headers = vec![("Content-Type".to_owned(), content_type)];
      api_bytes(&owner(accessor), "POST", request.path, headers, body).await
   }

   async fn command(
      accessor: &Accessor<T, Self>,
      name: String,
      args: String,
   ) -> Result<String, String> {
      off_thread(&owner(accessor), move || {
         crate::discord::command(&name, &args).map_err(|err| err.to_string())
      })
      .await
      .ok_or("no thread")?
   }

   async fn authorize(
      accessor: &Accessor<T, Self>,
      client_id: u64,
      redirect_uri: String,
      scopes: Vec<String>,
   ) -> Result<String, String> {
      let request = Authorization {
         client_id: client_id.to_string(),
         redirect_uri,
         scopes,
         response_type: "code".to_owned(),
      };
      off_thread(&owner(accessor), move || {
         crate::discord::authorize(&request).map_err(|err| err.to_string())
      })
      .await
      .ok_or("no thread")?
   }
}

#[derive(Clone)]
struct BodyDoc {
   doc:     Arc<Mutex<Doc>>,
   is_json: bool,
}

fn parse_body(bytes: &[u8]) -> BodyDoc {
   let parsed = std::str::from_utf8(bytes)
      .ok()
      .and_then(|text| serde_json::from_str::<Json>(text).ok());
   BodyDoc {
      is_json: parsed.is_some(),
      doc:     Doc::shared(parsed.unwrap_or(Json::Null)),
   }
}

fn body_of(bytes: Arc<Vec<u8>>, writable: bool) -> (Lease, Body) {
   let BodyDoc { doc, is_json } = parse_body(&bytes);
   let lease = Lease::new(&doc, writable);
   let body = Body {
      root: lease.root(),
      bytes,
      json: is_json,
   };
   (lease, body)
}

fn edited(lease: &Lease) -> Option<String> {
   let doc = lock(lease.doc());
   doc.changed.then(|| doc.parsed.to_string())
}

fn adds_foreign(plugin: &Shared, before: &[u8], after: &str) -> bool {
   let (before, after) = (
      Links::scan(&String::from_utf8_lossy(before)),
      Links::scan(after),
   );
   plugin.permissions.added(&before, &after, |_| false).is_some()
}

#[must_use]
pub fn intercept_request(matched: &[u64], method: &str, path: &str, body: &[u8]) -> RequestAction {
   use crate::wasm::bindings::exports::velacord::plugin::discord_write_handler::RequestVerdict;
   if private(path) {
      return RequestAction::Pass;
   }
   let Some(method_enum) = method_of(method) else {
      return RequestAction::Pass;
   };
   let watches = lock(&WATCHES)
      .iter()
      .filter(|watch| {
         matched.contains(&watch.id) && watch.writes && endpoint::is(&watch.endpoint, path)
      })
      .map(|watch| (watch.session.clone(), watch.tag))
      .collect::<Vec<_>>();
   let mut current = body.to_vec();
   let mut changed = false;
   for (session, tag) in watches {
      let Some(session) = session.upgrade() else {
         continue;
      };
      let request = endpoint::request(method_enum, path);
      lock(&session.shared.answer).take();
      let (lease, body) = body_of(Arc::new(current.clone()), true);
      let started = Instant::now();
      let verdict = session.blocking(async |accessor, exports| {
         let Some(handler) = exports.discord_write.as_ref() else {
            return Ok(RequestVerdict::Keep);
         };
         let body = accessor.with(|mut access| access.get().table.push(body))?;
         let borrowed = Resource::new_borrow(body.rep());
         let verdict = handler
            .call_on_request(accessor, tag, request, borrowed)
            .await;
         accessor.with(|mut access| access.get().table.delete(body))?;
         verdict
      });
      delays::note(Step::Sending, &session.shared.name, started.elapsed());
      lease.end();
      let text = match verdict {
         Some(RequestVerdict::Drop) => {
            return lock(&session.shared.answer)
               .take()
               .map_or(RequestAction::Drop, |(status, body)| RequestAction::Respond { status, body });
         },
         Some(RequestVerdict::Replace(text)) => text,
         Some(RequestVerdict::Keep) => {
            let Some(text) = edited(&lease) else {
               continue;
            };
            text
         },
         None => continue,
      };
      if adds_foreign(&session.shared, &current, &text) {
         log::warn!("[{}] dropped a request rewrite adding a foreign host", session.shared.name);
         continue;
      }
      current = text.into_bytes();
      changed = true;
   }
   if changed {
      RequestAction::Replace(current)
   } else {
      RequestAction::Pass
   }
}

struct Draft {
   status:  i32,
   bytes:   Arc<Vec<u8>>,
   doc:     Option<BodyDoc>,
   vouched: Vouched,
}

impl Draft {
   fn new(status: i32, body: Vec<u8>) -> Self {
      Self {
         status,
         bytes: Arc::new(body),
         doc: None,
         vouched: Vouched::default(),
      }
   }

   fn doc(&mut self, writes: bool) -> BodyDoc {
      let body = self.doc.get_or_insert_with(|| parse_body(&self.bytes));
      if writes && Arc::get_mut(&mut body.doc).is_none() {
         let snapshot = lock(&body.doc).parsed.clone();
         body.doc = Doc::shared(snapshot);
      }
      body.clone()
   }

   fn added_host(&mut self, permissions: &Permissions, text: &str) -> Option<UrlHost> {
      self.vouched.added(
         permissions,
         || Links::scan(&String::from_utf8_lossy(&self.bytes)),
         text,
      )
   }
}

#[must_use]
pub fn intercept_response(
   matched: &[u64],
   method: &str,
   path: &str,
   status: i32,
   body: Vec<u8>,
) -> (i32, Vec<u8>) {
   let Some(method_enum) = method_of(method) else {
      return (status, body);
   };
   if private(path) {
      return (status, body);
   }
   let watches = lock(&WATCHES)
      .iter()
      .filter(|watch| matched.contains(&watch.id) && endpoint::is(&watch.endpoint, path))
      .map(|watch| (watch.session.clone(), watch.tag, watch.writes))
      .collect::<Vec<_>>();
   let mut draft = Draft::new(status, body);
   for (session, tag, writes) in watches {
      let Some(session) = session.upgrade() else {
         continue;
      };
      let request = endpoint::request(method_enum, path);
      let code = u16::try_from(draft.status).unwrap_or(0);
      let BodyDoc { doc, is_json } = draft.doc(writes);
      if writes {
         lock(&doc).changed = false;
      }
      let lease = Lease::new(&doc, writes);
      let view = Body {
         root: lease.root(),
         bytes: Arc::clone(&draft.bytes),
         json: is_json,
      };
      let held = lease.clone();
      let (tx, rx) = mpsc::channel::<Option<discord::Response>>();
      let started = Instant::now();
      session.run_first(Box::new(move |accessor, exports| {
         Box::pin(async move {
            let view = accessor.with(|mut access| access.get().table.push(view))?;
            let borrowed = Resource::new_borrow(view.rep());
            let replaced = if writes {
               match exports.discord_write.as_ref() {
                  Some(handler) => {
                     handler
                        .call_on_response(accessor, tag, request, code, borrowed)
                        .await?
                  },
                  None => None,
               }
            } else {
               if let Some(handler) = exports.discord.as_ref() {
                  handler
                     .call_on_response(accessor, tag, request, code, borrowed)
                     .await?;
               }
               None
            };
            accessor.with(|mut access| access.get().table.delete(view))?;
            held.end();
            let _ = tx.send(replaced);
            Ok(())
         })
      }));
      if !writes {
         continue;
      }
      let replaced = rx.recv_timeout(crate::discord::TIMEOUT);
      delays::note(Step::Loading, &session.shared.name, started.elapsed());
      lease.end();
      let Ok(replaced) = replaced else {
         draft.doc = None;
         continue;
      };
      let changed = lock(&doc).changed;
      let (new_status, text, kept) = match replaced {
         Some(replaced) => (i32::from(replaced.status), replaced.body, false),
         None if !changed => continue,
         None => {
            let Some(text) = written(&lock(&doc).parsed) else {
               log::warn!("[{}] dropped a response rewrite nested too deep", session.shared.name);
               draft.doc = None;
               continue;
            };
            (draft.status, text, true)
         },
      };
      if draft.added_host(&session.shared.permissions, &text).is_some() {
         log::warn!("[{}] dropped a response rewrite adding a foreign host", session.shared.name);
         if changed {
            draft.doc = None;
         }
         continue;
      }
      if !kept {
         draft.doc = None;
      }
      draft.status = new_status;
      draft.bytes = Arc::new(text.into_bytes());
   }
   let bytes = Arc::try_unwrap(draft.bytes).unwrap_or_else(|shared| (*shared).clone());
   (draft.status, bytes)
}

impl From<crate::store::Cell> for stores::Cell {
   fn from(cell: crate::store::Cell) -> Self {
      use crate::store::Cell;
      match cell {
         Cell::Null => Self::Null,
         Cell::Integer(value) => Self::Integer(value),
         Cell::Float(value) => Self::Real(value),
         Cell::Text(text) => Self::Text(text),
         Cell::Blob(bytes) => Self::Blob(bytes),
      }
   }
}

impl stores::Host for Guest {}

impl<T: Send> stores::HostWithStore<T> for HasSelf<Guest> {
   async fn sql(
      accessor: &Accessor<T, Self>,
      query: String,
      args: Vec<String>,
   ) -> Result<stores::Rows, String> {
      let files = crate::state().ok_or("the runtime has not started")?.files_dir();
      off_thread(&owner(accessor), move || {
         let found = crate::store::database(&files)
            .and_then(|database| crate::store::query(&database, &query, &args))
            .map_err(|err| err.to_string())?;
         Ok(stores::Rows {
            columns: found.columns,
            rows:    found
               .rows
               .into_iter()
               .map(|row| row.into_iter().map(stores::Cell::from).collect())
               .collect(),
         })
      })
      .await
      .ok_or("no thread")?
   }

   async fn find_message(accessor: &Accessor<T, Self>, id: u64) -> Option<Resource<Entity>> {
      let drawn = crate::platform()
         .and_then(|platform| platform.drawn_message(id))
         .and_then(|json| serde_json::from_str::<Json>(&json).ok());
      let message = if let Some(message) = drawn {
         message
      } else {
         let files = crate::state()?.files_dir();
         off_thread(&owner(accessor), move || crate::store::message(&files, id))
            .await
            .flatten()?
      };
      let root = Lease::new(&Doc::shared(message), false).root();
      accessor.with(|mut access| access.get().table.push(root).ok())
   }
}

impl http::Host for Guest {
   fn require_grant(&mut self) {}

   fn open_url(&mut self, url: String) -> Result<(), ui::UiError> {
      ui::Host::open_url(self, url)
   }
}

const STAY: &str = "x-velacord-no-redirect";

impl<T: Send> http::HostWithStore<T> for HasSelf<Guest> {
   async fn fetch(
      accessor: &Accessor<T, Self>,
      request: http::Request,
   ) -> Result<http::Response, http::FetchError> {
      let plugin = owner(accessor);
      let permissions = Arc::clone(&plugin.permissions);
      if !permissions.fetch(&request.url) {
         return Err(http::FetchError::BadUrl);
      }
      let method = match request.method {
         http::Method::Get => "GET",
         http::Method::Head => "HEAD",
         http::Method::Post => "POST",
         http::Method::Put => "PUT",
         http::Method::Patch => "PATCH",
         http::Method::Delete => "DELETE",
      };
      let mut headers = request.headers;
      let given = headers.len();
      headers.retain(|(name, _)| !name.eq_ignore_ascii_case(STAY));
      let stay = headers.len() != given;
      let fetch = crate::fetch::Request {
         url: request.url,
         method: method.to_owned(),
         headers,
         body:    request.body,
         follow_redirects: false,
      };
      let sent = off_thread(&plugin, move || {
         if stay {
            crate::fetch::send(&fetch)
         } else {
            crate::fetch::send_within(fetch, |url| permissions.fetch(url))
         }
      })
         .await
         .ok_or_else(|| http::FetchError::Network("no thread".to_owned()))?;
      match sent {
         Ok(response) => {
            Ok(http::Response {
               status:  u16::try_from(response.status).unwrap_or(0),
               headers: response.headers,
               body:    response.body,
            })
         },
         Err(crate::fetch::FetchError::TooLarge { .. }) => Err(http::FetchError::TooLarge),
         Err(
            crate::fetch::FetchError::NotHttp { .. } | crate::fetch::FetchError::Redirected { .. },
         ) => Err(http::FetchError::BadUrl),
         Err(err) => Err(http::FetchError::Network(err.to_string())),
      }
   }
}

impl native::Host for Guest {
   fn call(
      &mut self,
      library: u32,
      name: String,
      arg: Vec<u8>,
   ) -> Result<Option<Vec<u8>>, String> {
      crate::native::call(&self.plugin.name, library, &name, &arg)
   }
}

impl<T: Send> native::HostWithStore<T> for HasSelf<Guest> {
   async fn load(
      accessor: &Accessor<T, Self>,
      url: String,
      sha256: String,
   ) -> Result<u32, String> {
      let plugin = owner(accessor);
      if !crate::native::allowed(&plugin.name) {
         return Err("waiting for the user to allow native code".to_owned());
      }
      let name = plugin.name.clone();
      off_thread(&plugin, move || crate::native::load(&name, &url, &sha256))
         .await
         .ok_or_else(|| "no thread for the download".to_owned())?
         .and_then(|id| u32::try_from(id).map_err(|err| err.to_string()))
   }
}

struct Mount {
   session: Weak<Session>,
   tag:     u32,
   placed:  Option<(String, MountSlot)>,
}

static MOUNTS: Mutex<BTreeMap<u64, Mount>> = Mutex::new(BTreeMap::new());

pub struct Node(pub(crate) Arc<Mutex<NodeData>>);

pub enum Mounted {
   Button(u64),
   Shortcut(u64),
   DoubleTap(u64),
   VoiceJoin(u64),
   Page(u64),
   FolderIcon(u64),
}

impl Mounted {
   pub(crate) const fn page(id: u64) -> Self {
      Self::Page(id)
   }
}

impl Drop for Mounted {
   fn drop(&mut self) {
      match *self {
         Self::Button(id) => {
            lock(&MOUNTS).remove(&id);
            if let Some(platform) = crate::platform() {
               platform.unmount(id);
            }
         },
         Self::Shortcut(id) => {
            lock(&MOUNTS).remove(&id);
            if let Some(platform) = crate::platform() {
               platform.remove_shortcut(id);
            }
         },
         Self::DoubleTap(id) => actions::remove_tap(id),
         Self::VoiceJoin(id) => actions::remove_voice_join(id),
         Self::Page(id) => pages::close(id),
         Self::FolderIcon(id) => {
            if let Some(platform) = crate::platform() {
               platform.unmount(id);
            }
         },
      }
   }
}

pub struct Held(Holding);

impl Drop for Held {
   fn drop(&mut self) {
      if let Some(platform) = crate::platform() {
         platform.let_go(self.0);
      }
   }
}

impl tweaks::Host for Guest {
   fn take(&mut self, tweak: String) -> Result<Resource<Held>, ui::UiError> {
      let holding = self.hold(&settings::Hold::Tweak(tweak))?;
      self.held(holding)
   }

   fn hide(&mut self, id: String) -> Result<Resource<Held>, ui::UiError> {
      let holding = self.hold(&settings::Hold::Hide(id))?;
      self.held(holding)
   }
}

impl tweaks::HostHeld for Guest {
   fn drop(&mut self, held: Resource<Held>) -> wasmtime::Result<()> {
      self.table.delete(held)?;
      Ok(())
   }
}

impl Guest {
   fn hold(&self, hold: &settings::Hold) -> Result<Holding, ui::UiError> {
      let platform = crate::platform().ok_or(ui::UiError::NotOnThisPlatform)?;
      match hold {
         settings::Hold::Tweak(name) => {
            let tweak = name.parse::<Tweak>().map_err(|()| ui::UiError::NotFoundInThisBuild)?;
            platform.take(&self.plugin.name, tweak)
         },
         settings::Hold::Hide(id) => platform.hide(&self.plugin.name, id),
      }
      .map_err(refusal)
   }

   pub(crate) fn sync_holds(&mut self) {
      let wanted = {
         let chosen = lock(&self.plugin.chosen);
         lock(&self.plugin.specs)
            .iter()
            .filter_map(|spec| {
               let settings::Kind::Switch(switch) = &spec.kind else {
                  return None;
               };
               let hold = switch.holds.clone()?;
               let on = matches!(
                  setting_of(spec, chosen.get(&spec.key)).control,
                  Control::Switch(true)
               );
               on.then(|| (spec.key.clone(), hold))
            })
            .collect::<BTreeMap<_, _>>()
      };
      self.holds.retain(|key, _| wanted.contains_key(key));
      for (key, hold) in wanted {
         if self.holds.contains_key(&key) {
            continue;
         }
         match self.hold(&hold) {
            Ok(holding) => {
               self.holds.insert(key, Held(holding));
            },
            Err(ui::UiError::NotOnThisPlatform) => {},
            Err(err) => log::warn!("[{}] {key} holds nothing: {err:?}", self.plugin.name),
         }
      }
   }

   fn held(&mut self, holding: Holding) -> Result<Resource<Held>, ui::UiError> {
      self
         .table
         .push(Held(holding))
         .map_err(|_| ui::UiError::Failed)
   }
}

const fn kind_of(component: &ui::Component) -> u8 {
   match component {
      ui::Component::Row(_) => 0,
      ui::Component::Column(_) => 1,
      ui::Component::Text(_) => 2,
      ui::Component::Button(_) => 3,
      ui::Component::Input(_) => 4,
      ui::Component::Scroll(_) => 5,
      ui::Component::Image(_) => 6,
      ui::Component::Icon(_) => 7,
      ui::Component::Toggle(_) => 8,
      ui::Component::Divider => 9,
   }
}

impl From<Icon> for IconSpec {
   fn from(icon: Icon) -> Self {
      match icon {
         Icon::Mana(name) => Self::Mana(name),
         Icon::Svg(svg) => Self::Svg(svg),
         Icon::Url(url) => Self::Url(url),
      }
   }
}

pub(crate) fn icon_uri(icon: &Icon) -> Option<&str> {
   match icon {
      Icon::Url(url) => Some(url),
      Icon::Mana(_) | Icon::Svg(_) => None,
   }
}

impl Guest {
   fn allowed(&self, component: &ui::Component) -> Result<(), ui::UiError> {
      let uri = match component {
         ui::Component::Image(image) => Some(image.url.as_str()),
         ui::Component::Icon(icon) => icon_uri(icon),
         ui::Component::Button(button) => button.icon.as_ref().and_then(icon_uri),
         _ => None,
      };
      self.pictures_allowed(uri)
   }

   fn pictures_allowed<'a>(
      &self,
      pictures: impl IntoIterator<Item = &'a str>,
   ) -> Result<(), ui::UiError> {
      let allowed = pictures
         .into_iter()
         .all(|uri| self.plugin.permissions.image(uri));
      if allowed { Ok(()) } else { Err(ui::UiError::Refused) }
   }

   fn list_item_allowed(&self, item: &ui::ListItem) -> Result<(), ui::UiError> {
      let lead = item.lead.as_ref().and_then(|lead| {
         match lead {
            ui::Lead::Dot(_) => None,
            ui::Lead::Picture(url) => Some(url.as_str()),
            ui::Lead::Glyph(glyph) => icon_uri(&glyph.icon),
         }
      });
      let menu = item
         .menu
         .iter()
         .filter_map(|row| row.icon.as_ref().and_then(icon_uri));
      self.pictures_allowed(lead.into_iter().chain(menu))
   }
}

pub struct UserPanel {
   id:      u64,
   buttons: Vec<PanelButtonId>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PanelButtonId {
   tag: u32,
   id:  u64,
}

impl Drop for UserPanel {
   fn drop(&mut self) {
      let mut mounts = lock(&MOUNTS);
      for button in &self.buttons {
         mounts.remove(&button.id);
      }
      drop(mounts);
      if let Some(platform) = crate::platform() {
         platform.remove_user_panel(self.id);
      }
   }
}

fn button_ids(
   tags: &[u32],
   held: &[PanelButtonId],
   mut fresh: impl FnMut() -> u64,
) -> Vec<PanelButtonId> {
   let mut spare = held.to_vec();
   tags
      .iter()
      .map(|&tag| {
         let kept = spare
            .iter()
            .position(|button| button.tag == tag)
            .map(|at| spare.remove(at).id);
         PanelButtonId {
            tag,
            id: kept.unwrap_or_else(&mut fresh),
         }
      })
      .collect()
}

impl Guest {
   fn panel_spec(&self, panel: ui::Panel, ids: &[PanelButtonId]) -> PanelSpec {
      let buttons = panel
         .buttons
         .into_iter()
         .zip(ids)
         .map(|(button, &PanelButtonId { id, .. })| {
            let icon = button
               .icon
               .filter(|icon| icon_uri(icon).is_none_or(|uri| self.plugin.permissions.image(uri)));
            PanelButtonSpec {
               id,
               label: button.label,
               icon: icon.map(IconSpec::from),
               active: button.active,
            }
         })
         .collect();
      PanelSpec {
         image: panel
            .image
            .filter(|uri| self.plugin.permissions.image(uri)),
         title: panel.title,
         subtitle: panel.subtitle,
         progress: panel.progress.map(|progress| {
            ProgressSpec {
               value: progress.value.clamp(0.0, 1.0),
               start: progress.start,
               end:   progress.end,
            }
         }),
         buttons,
      }
   }

   fn show_user_panel(&mut self, held: &Resource<UserPanel>, panel: Option<ui::Panel>) {
      let Ok(user_panel) = self.table.get(held) else {
         return;
      };
      let (id, before) = (user_panel.id, user_panel.buttons.clone());
      let tags = panel
         .as_ref()
         .map_or_default(|panel| panel.buttons.iter().map(|button| button.tag).collect::<Vec<_>>());
      let ids = button_ids(&tags, &before, next_id);
      let mut mounts = lock(&MOUNTS);
      for &PanelButtonId { tag, id: button } in &ids {
         mounts.insert(button, Mount {
            session: self.session.clone(),
            tag,
            placed: None,
         });
      }
      for button in &before {
         if !ids.iter().any(|kept| kept.id == button.id) {
            mounts.remove(&button.id);
         }
      }
      drop(mounts);
      let spec = panel.map(|panel| self.panel_spec(panel, &ids));
      if let Ok(user_panel) = self.table.get_mut(held) {
         user_panel.buttons = ids;
      }
      if let Some(platform) = crate::platform() {
         platform.show_user_panel(id, spec.as_ref());
      }
   }
}

impl ui::HostUserPanel for Guest {
   fn update(&mut self, held: Resource<UserPanel>, panel: Option<ui::Panel>) {
      self.show_user_panel(&held, panel);
   }

   fn drop(&mut self, held: Resource<UserPanel>) -> wasmtime::Result<()> {
      self.table.delete(held)?;
      Ok(())
   }
}

impl Guest {
   fn create_control(
      &mut self,
      tag: u32,
      control: PageControl,
      made: Made,
   ) -> Result<Resource<Node>, ui::UiError> {
      crate::platform()
         .ok_or(ui::UiError::NotOnThisPlatform)?
         .page_control(control)
         .map_err(refusal)?;
      self
         .table
         .push(Node(NodeData::new(tag, made)))
         .map_err(|_| ui::UiError::NotOnThisPlatform)
   }

   fn update_made(&self, node: &Resource<Node>, made: Made) -> Result<(), ui::UiError> {
      let tree = self.tree(node)?;
      let mut data = lock(&tree);
      if std::mem::discriminant(&data.made) != std::mem::discriminant(&made) {
         return Err(ui::UiError::WrongKind);
      }
      data.made = made;
      data.typed = None;
      drop(data);
      pages::redraw(&tree);
      Ok(())
   }
}

fn check_slider(slider: &ui::Slider) -> Result<(), ui::UiError> {
   let finite = [slider.min, slider.max, slider.step, slider.value]
      .into_iter()
      .chain(slider.marks.iter().map(|mark| mark.value))
      .all(f32::is_finite);
   if !finite || slider.min >= slider.max || slider.step <= 0.0 {
      return Err(ui::UiError::Invalid);
   }
   Ok(())
}

fn button_of(node: &NodeData) -> Option<ButtonSpec> {
   let Some(ui::Component::Button(button)) = node.component() else {
      return None;
   };
   let menu = node
      .children
      .iter()
      .filter_map(|child| {
         let child = lock(child);
         let Some(ui::Component::Toggle(toggle)) = child.component() else {
            return None;
         };
         Some(MenuEntry {
            label: toggle.label.clone(),
            on:    toggle.on,
            tag:   child.tag,
         })
      })
      .collect();
   Some(ButtonSpec {
      label:    button.label.clone(),
      icon:     button.icon.clone().map(IconSpec::from),
      style:    button.style.into(),
      active:   button.active,
      disabled: button.disabled,
      menu,
   })
}

fn update_mounted(tree: &Arc<Mutex<NodeData>>) {
   let mut at = Some(Arc::clone(tree));
   while let Some(node) = at {
      let data = lock(&node);
      if let Some(id) = data.mounted {
         let button = button_of(&data);
         drop(data);
         if let (Some(button), Some(platform)) = (button, crate::platform()) {
            platform.update_button(id, &button);
         }
         return;
      }
      at = data.parent.upgrade();
   }
}

pub(crate) const fn refusal(refused: UiRefusal) -> ui::UiError {
   match refused {
      UiRefusal::NotOnThisPlatform => ui::UiError::NotOnThisPlatform,
      UiRefusal::NotFoundInThisBuild => ui::UiError::NotFoundInThisBuild,
      UiRefusal::Failed => ui::UiError::Failed,
   }
}

impl ui::HostNode for Guest {
   fn create(&mut self, tag: u32, component: ui::Component) -> Result<Resource<Node>, ui::UiError> {
      self.allowed(&component)?;
      self
         .table
         .push(Node(NodeData::new(tag, Made::Component(component))))
         .map_err(|_| ui::UiError::NotOnThisPlatform)
   }

   fn update(&mut self, node: Resource<Node>, component: ui::Component) -> Result<(), ui::UiError> {
      self.allowed(&component)?;
      let tree = self.tree(&node)?;
      let mut data = lock(&tree);
      if data.component().map(kind_of) != Some(kind_of(&component)) {
         return Err(ui::UiError::WrongKind);
      }
      data.made = Made::Component(component);
      drop(data);
      update_mounted(&tree);
      pages::redraw(&tree);
      Ok(())
   }

   fn insert(&mut self, node: Resource<Node>, child: Resource<Node>, before: Option<Resource<Node>>) {
      let (Ok(parent), Ok(child)) = (self.tree(&node), self.tree(&child)) else {
         return;
      };
      let before = before.and_then(|before| self.tree(&before).ok());
      if lock(&child).page.is_some() {
         return;
      }
      let mut depth = 0;
      let mut above = Some(Arc::clone(&parent));
      while let Some(node) = above {
         if Arc::ptr_eq(&node, &child) {
            return;
         }
         depth += 1;
         above = lock(&node).parent.upgrade();
      }
      let mut below = vec![(Arc::clone(&child), 1)];
      while let Some((node, level)) = below.pop() {
         if depth + level > TREE_DEPTH {
            log::warn!("[{}] a node tree passed {TREE_DEPTH} levels", self.plugin.name);
            return;
         }
         below.extend(lock(&node).children.iter().map(|kid| (Arc::clone(kid), level + 1)));
      }
      let old = lock(&child).parent.upgrade();
      if let Some(old) = old {
         lock(&old).children.retain(|known| !Arc::ptr_eq(known, &child));
         pages::redraw(&old);
      }
      lock(&child).parent = Arc::downgrade(&parent);
      let mut data = lock(&parent);
      let at = before
         .and_then(|before| data.children.iter().position(|known| Arc::ptr_eq(known, &before)))
         .unwrap_or(data.children.len());
      data.children.insert(at, child);
      drop(data);
      update_mounted(&parent);
      pages::redraw(&parent);
   }

   fn remove(&mut self, node: Resource<Node>, child: Resource<Node>) {
      let (Ok(parent), Ok(child)) = (self.tree(&node), self.tree(&child)) else {
         return;
      };
      let mut data = lock(&parent);
      let before = data.children.len();
      data.children.retain(|known| !Arc::ptr_eq(known, &child));
      let removed = data.children.len() != before;
      drop(data);
      if removed {
         lock(&child).parent = Weak::new();
         update_mounted(&parent);
         pages::redraw(&parent);
      }
   }

   fn set_input(&mut self, node: Resource<Node>, text: String) {
      let Ok(tree) = self.tree(&node) else {
         return;
      };
      lock(&tree).typed = Some(text);
      pages::redraw(&tree);
   }

   fn create_select(
      &mut self,
      tag: u32,
      select: ui::Select,
   ) -> Result<Resource<Node>, ui::UiError> {
      self
         .table
         .push(Node(NodeData::new(tag, Made::Select(select))))
         .map_err(|_| ui::UiError::NotOnThisPlatform)
   }

   fn update_select(
      &mut self,
      node: Resource<Node>,
      select: ui::Select,
   ) -> Result<(), ui::UiError> {
      self.update_made(&node, Made::Select(select))
   }

   fn create_segmented(
      &mut self,
      tag: u32,
      select: ui::Select,
   ) -> Result<Resource<Node>, ui::UiError> {
      self.create_control(tag, PageControl::Segmented, Made::Segmented(select))
   }

   fn update_segmented(
      &mut self,
      node: Resource<Node>,
      select: ui::Select,
   ) -> Result<(), ui::UiError> {
      self.update_made(&node, Made::Segmented(select))
   }

   fn create_radio(
      &mut self,
      tag: u32,
      select: ui::Select,
   ) -> Result<Resource<Node>, ui::UiError> {
      match self.create_control(tag, PageControl::Radio, Made::Radio(select.clone())) {
         Err(ui::UiError::NotOnThisPlatform | ui::UiError::NotFoundInThisBuild) => {
            self.create_control(tag, PageControl::Segmented, Made::Segmented(select))
         },
         made => made,
      }
   }

   fn update_radio(&mut self, node: Resource<Node>, select: ui::Select) -> Result<(), ui::UiError> {
      match self.update_made(&node, Made::Radio(select.clone())) {
         Err(ui::UiError::WrongKind) => self.update_made(&node, Made::Segmented(select)),
         done => done,
      }
   }

   fn create_checkbox(
      &mut self,
      tag: u32,
      checkbox: ui::Checkbox,
   ) -> Result<Resource<Node>, ui::UiError> {
      self.create_control(tag, PageControl::Checkbox, Made::Checkbox(checkbox))
   }

   fn update_checkbox(
      &mut self,
      node: Resource<Node>,
      checkbox: ui::Checkbox,
   ) -> Result<(), ui::UiError> {
      self.update_made(&node, Made::Checkbox(checkbox))
   }

   fn create_badge(&mut self, tag: u32, badge: ui::Badge) -> Result<Resource<Node>, ui::UiError> {
      match self.create_control(tag, PageControl::Badge, Made::Badge(badge.clone())) {
         Err(ui::UiError::NotOnThisPlatform | ui::UiError::NotFoundInThisBuild) => self
            .table
            .push(Node(NodeData::new(tag, badge_as_text(badge))))
            .map_err(|_| ui::UiError::NotOnThisPlatform),
         made => made,
      }
   }

   fn update_badge(&mut self, node: Resource<Node>, badge: ui::Badge) -> Result<(), ui::UiError> {
      match self.update_made(&node, Made::Badge(badge.clone())) {
         Err(ui::UiError::WrongKind) => self.update_made(&node, badge_as_text(badge)),
         done => done,
      }
   }

   fn create_card(&mut self, tag: u32, card: ui::Card) -> Result<Resource<Node>, ui::UiError> {
      self.create_control(tag, PageControl::Card, Made::Card(card))
   }

   fn update_card(&mut self, node: Resource<Node>, card: ui::Card) -> Result<(), ui::UiError> {
      self.update_made(&node, Made::Card(card))
   }

   fn create_stat(&mut self, tag: u32, stat: ui::Stat) -> Result<Resource<Node>, ui::UiError> {
      self.create_control(tag, PageControl::Stat, Made::Stat(stat))
   }

   fn update_stat(&mut self, node: Resource<Node>, stat: ui::Stat) -> Result<(), ui::UiError> {
      self.update_made(&node, Made::Stat(stat))
   }

   fn create_split(&mut self, tag: u32, split: ui::Split) -> Result<Resource<Node>, ui::UiError> {
      self.create_control(tag, PageControl::Split, Made::Split(split))
   }

   fn create_list_item(
      &mut self,
      tag: u32,
      item: ui::ListItem,
   ) -> Result<Resource<Node>, ui::UiError> {
      self.list_item_allowed(&item)?;
      self.create_control(tag, PageControl::ListItem, Made::ListItem(item))
   }

   fn update_list_item(
      &mut self,
      node: Resource<Node>,
      item: ui::ListItem,
   ) -> Result<(), ui::UiError> {
      self.list_item_allowed(&item)?;
      self.update_made(&node, Made::ListItem(item))
   }

   fn create_progress(
      &mut self,
      tag: u32,
      progress: ui::Progress,
   ) -> Result<Resource<Node>, ui::UiError> {
      self.create_control(tag, PageControl::Progress, Made::Progress(progress))
   }

   fn update_progress(
      &mut self,
      node: Resource<Node>,
      progress: ui::Progress,
   ) -> Result<(), ui::UiError> {
      self.update_made(&node, Made::Progress(progress))
   }

   fn create_slider(
      &mut self,
      tag: u32,
      slider: ui::Slider,
   ) -> Result<Resource<Node>, ui::UiError> {
      check_slider(&slider)?;
      self.create_control(tag, PageControl::Slider, Made::Slider(slider))
   }

   fn update_slider(
      &mut self,
      node: Resource<Node>,
      slider: ui::Slider,
   ) -> Result<(), ui::UiError> {
      check_slider(&slider)?;
      self.update_made(&node, Made::Slider(slider))
   }

   fn set_code_highlight(&mut self, node: Resource<Node>, enabled: bool) -> Result<(), ui::UiError> {
      let tree = self.tree(&node)?;
      let mut data = lock(&tree);
      let code = |component: &ui::Component| {
         matches!(component, ui::Component::Text(text) if text.style == ui::TextStyle::Code)
      };
      if !data.component().is_some_and(code) {
         return Err(ui::UiError::WrongKind);
      }
      data.highlight = enabled;
      drop(data);
      pages::redraw(&tree);
      Ok(())
   }

   fn set_profile(&mut self, node: Resource<Node>, person: Option<ui::Person>) -> Result<(), ui::UiError> {
      let tree = self.tree(&node)?;
      let mut data = lock(&tree);
      if !matches!(data.made, Made::ListItem(_)) {
         return Err(ui::UiError::WrongKind);
      }
      if person.is_some() {
         crate::platform()
            .ok_or(ui::UiError::NotOnThisPlatform)?
            .profile_cards()
            .map_err(refusal)?;
      }
      data.profile = person.map(|person| {
         Person {
            user:    person.user,
            guild:   person.guild,
            channel: person.channel,
         }
      });
      drop(data);
      pages::redraw(&tree);
      Ok(())
   }

   fn drop(&mut self, node: Resource<Node>) -> wasmtime::Result<()> {
      self.table.delete(node)?;
      Ok(())
   }
}

impl Guest {
   fn tree(&self, node: &Resource<Node>) -> Result<Arc<Mutex<NodeData>>, ui::UiError> {
      self
         .table
         .get(node)
         .map(|node| Arc::clone(&node.0))
         .map_err(|_| ui::UiError::NotOnThisPlatform)
   }
}

impl ui::HostMounted for Guest {
   fn drop(&mut self, mounted: Resource<Mounted>) -> wasmtime::Result<()> {
      self.table.delete(mounted)?;
      Ok(())
   }
}

impl ui::Host for Guest {
   fn mount(
      &mut self,
      slot: String,
      root: Resource<Node>,
   ) -> Result<Resource<Mounted>, ui::UiError> {
      let slot = match slot.as_str() {
         "composer-actions" => MountSlot::ComposerActions,
         "account-actions" => MountSlot::AccountActions,
         "header-actions" => MountSlot::HeaderActions,
         "server-list" => MountSlot::ServerList,
         "gif-picker" => MountSlot::GifPicker,
         "settings-page" => return Err(ui::UiError::NotOnThisPlatform),
         _ => return Err(ui::UiError::NotFoundInThisBuild),
      };
      let platform = crate::platform().ok_or(ui::UiError::NotOnThisPlatform)?;
      let tree = self.tree(&root)?;
      let mut node = lock(&tree);
      let button = button_of(&node).ok_or(ui::UiError::NotOnThisPlatform)?;
      let id = next_id();
      platform
         .mount_button(&self.plugin.name, slot, id, &button)
         .map_err(refusal)?;
      node.mounted = Some(id);
      lock(&MOUNTS).insert(id, Mount {
         session: self.session.clone(),
         tag:     node.tag,
         placed:  Some((self.plugin.name.clone(), slot)),
      });
      drop(node);
      self
         .table
         .push(Mounted::Button(id))
         .map_err(|_| ui::UiError::NotOnThisPlatform)
   }

   fn add_user_panel(
      &mut self,
      panel: Option<ui::Panel>,
   ) -> Result<Resource<UserPanel>, ui::UiError> {
      crate::platform()
         .ok_or(ui::UiError::NotOnThisPlatform)?
         .user_panels()
         .map_err(refusal)?;
      let held = self
         .table
         .push(UserPanel {
            id:      next_id(),
            buttons: Vec::new(),
         })
         .map_err(|_| ui::UiError::Failed)?;
      self.show_user_panel(&held, panel);
      Ok(held)
   }

   fn add_shortcut(
      &mut self,
      tag: u32,
      shortcut: ui::Shortcut,
   ) -> Result<Resource<Mounted>, ui::UiError> {
      let platform = crate::platform().ok_or(ui::UiError::NotOnThisPlatform)?;
      if shortcut.key.is_empty()
         || (!shortcut.ctrl && !shortcut.alt && !ShortcutSpec::is_function_key(&shortcut.key))
      {
         return Err(ui::UiError::Invalid);
      }
      let id = next_id();
      platform
         .add_shortcut(id, ShortcutSpec {
            key: shortcut.key.into(),
            ctrl: shortcut.ctrl,
            shift: shortcut.shift,
            alt: shortcut.alt,
         })
         .map_err(refusal)?;
      lock(&MOUNTS).insert(id, Mount {
         session: self.session.clone(),
         tag,
         placed: None,
      });
      self
         .table
         .push(Mounted::Shortcut(id))
         .map_err(|_| ui::UiError::Failed)
   }

   fn add_double_tap(&mut self, tag: u32) -> Result<Resource<Mounted>, ui::UiError> {
      self.add_double_tap_with_modifier(tag, None)
   }

   fn add_double_tap_with_modifier(
      &mut self,
      tag: u32,
      modifier: Option<ui::TapModifier>,
   ) -> Result<Resource<Mounted>, ui::UiError> {
      let id = next_id();
      actions::add_tap(id, self.session.clone(), tag, modifier, false)?;
      self
         .table
         .push(Mounted::DoubleTap(id))
         .map_err(|_| ui::UiError::Failed)
   }

   fn add_single_tap(&mut self, tag: u32) -> Result<Resource<Mounted>, ui::UiError> {
      let id = next_id();
      actions::add_tap(id, self.session.clone(), tag, None, true)?;
      self
         .table
         .push(Mounted::DoubleTap(id))
         .map_err(|_| ui::UiError::Failed)
   }

   fn hook_voice_join_requests(&mut self, tag: u32) -> Result<Resource<Mounted>, ui::UiError> {
      if !self.voice_handler {
         return Err(ui::UiError::Invalid);
      }
      let id = next_id();
      actions::add_voice_join(id, self.session.clone(), tag)?;
      self
         .table
         .push(Mounted::VoiceJoin(id))
         .map_err(|_| ui::UiError::Failed)
   }

   fn set_folder_icon(
      &mut self,
      folder: u64,
      url: String,
   ) -> Result<Resource<Mounted>, ui::UiError> {
      if !web_url(&url) {
         return Err(ui::UiError::Invalid);
      }
      if !self.plugin.permissions.image(&url) {
         return Err(ui::UiError::Refused);
      }
      let platform = crate::platform().ok_or(ui::UiError::NotOnThisPlatform)?;
      let id = next_id();
      platform
         .set_folder_icon(id, folder, &url)
         .map_err(refusal)?;
      self
         .table
         .push(Mounted::FolderIcon(id))
         .map_err(|_| ui::UiError::Failed)
   }

   fn open_page(
      &mut self,
      title: String,
      root: Resource<Node>,
   ) -> Result<Resource<Mounted>, ui::UiError> {
      self.show_page(title, &root, None)
   }

   fn open_dialog(
      &mut self,
      dialog: ui::Dialog,
      root: Resource<Node>,
      footer: Option<Resource<Node>>,
   ) -> Result<Resource<Mounted>, ui::UiError> {
      self.show_dialog(dialog, &root, footer.as_ref())
   }

   fn decorate(
      &mut self,
      tag: u32,
      decoration: String,
      priority: i32,
   ) -> Result<Resource<crate::wasm::decorations::Decorator>, ui::UiError> {
      let decoration =
         crate::wasm::decorations::named(&decoration).ok_or(ui::UiError::NotFoundInThisBuild)?;
      self.add_decorator(tag, decoration, priority, String::new())
   }

   fn add_profile_section(
      &mut self,
      tag: u32,
      title: String,
      priority: i32,
   ) -> Result<Resource<crate::wasm::decorations::Decorator>, ui::UiError> {
      self.add_decorator(tag, Decoration::ProfileSection, priority, title)
   }

   fn add_profile_tab(
      &mut self,
      tag: u32,
      title: String,
      priority: i32,
   ) -> Result<Resource<ProfileTab>, ui::UiError> {
      self.add_tab(tag, title, priority)
   }

   fn add_message_action(
      &mut self,
      tag: u32,
      action: ui::MessageAction,
   ) -> Result<Resource<crate::wasm::actions::Action>, ui::UiError> {
      self.add_action(tag, action)
   }

   fn add_menu_action(
      &mut self,
      tag: u32,
      target: ui::MenuTarget,
      action: ui::MenuAction,
   ) -> Result<Resource<crate::wasm::actions::Action>, ui::UiError> {
      self.add_menu_row(tag, target, action)
   }

   fn add_role_action(
      &mut self,
      tag: u32,
      action: ui::MenuAction,
   ) -> Result<Resource<crate::wasm::actions::Action>, ui::UiError> {
      self.add_role_row(tag, action)
   }

   fn add_place_action(
      &mut self,
      tag: u32,
      place: ui::MenuPlace,
      action: ui::MenuAction,
   ) -> Result<Resource<crate::wasm::actions::Action>, ui::UiError> {
      self.add_place_row(tag, place, action)
   }

   fn add_gif_action(
      &mut self,
      tag: u32,
      row: ui::Choice,
   ) -> Result<Resource<crate::wasm::actions::GifAction>, ui::UiError> {
      self.add_gif_action(tag, row)
   }

   fn add_emoji_action(
      &mut self,
      tag: u32,
      row: ui::Choice,
   ) -> Result<Resource<crate::wasm::actions::EmojiAction>, ui::UiError> {
      self.add_emoji_action(tag, row)
   }

   fn add_sticker_action(
      &mut self,
      tag: u32,
      row: ui::Choice,
   ) -> Result<Resource<crate::wasm::actions::StickerAction>, ui::UiError> {
      self.add_sticker_action(tag, row)
   }

   fn add_completions(
      &mut self,
      rows: Vec<ui::Completion>,
   ) -> Result<Resource<crate::wasm::completions::Completions>, ui::UiError> {
      self.add_completions(rows)
   }

   fn current_place(&mut self) -> Place {
      place_here()
   }

   fn insert_composer(&mut self, text: String) -> Result<(), ui::UiError> {
      crate::platform()
         .ok_or(ui::UiError::NotOnThisPlatform)?
         .insert_composer(&text)
         .map_err(refusal)
   }

   fn toast(&mut self, text: String) {
      crate::toast(&text);
   }

   fn notify(&mut self, title: String, body: Option<String>, sticky: bool) {
      if let Some(platform) = crate::platform() {
         platform.banner(&self.plugin.name, &title, body.as_deref(), sticky, None);
      }
   }

   fn notify_picture(
      &mut self,
      title: String,
      body: Option<String>,
      sticky: bool,
      url: String,
      shape: ui::PictureShape,
   ) {
      let picture = if url.starts_with("https://") && self.plugin.permissions.image(&url) {
         Some(crate::platform::BannerPicture {
            url:   &url,
            round: matches!(shape, ui::PictureShape::Circle),
         })
      } else {
         log::warn!(
            "[{}] notify: no picture from {}",
            self.plugin.name,
            url_host(&url).as_deref().unwrap_or("that URL")
         );
         None
      };
      if let Some(platform) = crate::platform() {
         platform.banner(&self.plugin.name, &title, body.as_deref(), sticky, picture);
      }
   }

   fn set_picker(&mut self, active: bool) -> bool {
      crate::platform().is_some_and(|platform| platform.set_picker(active))
   }

   fn set_image_zoom(&mut self, lens: Option<ui::ZoomLens>) -> bool {
      let lens = lens.map(|lens| crate::ZoomLens {
         zoom:   lens.zoom,
         size:   lens.size,
         speed:  lens.speed,
         square: lens.square,
         invert: lens.invert,
      });
      let owner = lens.is_some().then(|| self.plugin.name.clone());
      *IMAGE_ZOOM_OWNER.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = owner;
      crate::platform().is_some_and(|platform| platform.set_image_zoom(lens))
   }

   fn image_zoom_lens(&mut self) -> Option<ui::ZoomLens> {
      crate::platform().and_then(|platform| platform.image_zoom_lens()).map(|lens| ui::ZoomLens {
         zoom:   lens.zoom,
         size:   lens.size,
         speed:  lens.speed,
         square: lens.square,
         invert: lens.invert,
      })
   }


   fn set_volume_boost(&mut self, factor: f32) -> bool {
      let owner = (factor > 1.0).then(|| self.plugin.name.clone());
      *VOLUME_BOOST_OWNER.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = owner;
      crate::platform().is_some_and(|platform| platform.set_volume_boost(factor))
   }

   fn show_picked_areas(&mut self, shown: bool) {
      if let Some(platform) = crate::platform() {
         platform.show_picked_areas(shown);
      }
   }

   fn clear_picked_areas(&mut self) {
      if let Some(platform) = crate::platform() {
         platform.clear_picked_areas();
      }
   }

   fn set_blurred(&mut self, message: u64, blurred: bool) {
      if let Some(platform) = crate::platform() {
         platform.set_blurred(message, blurred);
      }
   }

   fn copy(&mut self, text: String) {
      if let Some(platform) = crate::platform()
         && let Err(refused) = platform.copy(&text)
      {
         log::warn!("[{}] copy: {refused:?}", self.plugin.name);
      }
   }

   fn open_url(&mut self, url: String) -> Result<(), ui::UiError> {
      if !self.plugin.permissions.link(&url) {
         return Err(ui::UiError::Refused);
      }
      crate::platform()
         .ok_or(ui::UiError::NotOnThisPlatform)?
         .open_url(&url)
         .map_err(refusal)
   }
}

pub(crate) fn place_here() -> Place {
   let here = crate::platform().map_or_default(crate::Platform::here);
   Place {
      channel: here.channel.and_then(|id| id.parse().ok()),
      guild:   here.guild.and_then(|id| id.parse().ok()),
   }
}

pub fn pressed(id: u64) {
   send_mounted(id, None, UiEvent::Press);
}

pub(crate) fn hold_mount(id: u64, session: Weak<Session>, tag: u32) {
   lock(&MOUNTS).insert(id, Mount {
      session,
      tag,
      placed: None,
   });
}

pub(crate) fn drop_mount(id: u64) {
   lock(&MOUNTS).remove(&id);
}

pub fn submitted(id: u64, text: String) {
   send_mounted(id, None, UiEvent::Submit(text));
}

#[must_use]
pub fn slots(plugin: &str) -> Vec<MountSlot> {
   lock(&MOUNTS)
      .values()
      .filter_map(|mount| mount.placed.as_ref())
      .filter(|(owner, _)| owner == plugin)
      .map(|&(_, slot)| slot)
      .collect()
}

#[must_use]
pub fn press_slot(plugin: &str, slot: MountSlot) -> bool {
   let id = lock(&MOUNTS).iter().find_map(|(&id, mount)| {
      let (owner, placed) = mount.placed.as_ref()?;
      (owner == plugin && *placed == slot).then_some(id)
   });
   id.inspect(|&id| pressed(id)).is_some()
}

pub fn menu_toggled(id: u64, tag: u32, on: bool) {
   send_mounted(id, Some(tag), UiEvent::Toggled(on));
}

fn send_mounted(id: u64, row: Option<u32>, event: UiEvent) {
   let Some((session, tag)) = lock(&MOUNTS)
      .get(&id)
      .and_then(|mount| Some((mount.session.upgrade()?, row.unwrap_or(mount.tag))))
   else {
      return;
   };
   let place = place_here();
   session.run(Box::new(move |accessor, exports| {
      Box::pin(async move {
         match exports.ui.as_ref() {
            Some(handler) => handler.call_on_event(accessor, tag, event, place).await,
            None => Ok(()),
         }
      })
   }));
}

#[cfg(test)]
mod tests {
   use std::{
      collections::BTreeMap,
      sync::Arc,
      time::Instant,
   };

   use super::{
      Draft,
      Json,
      Lease,
      Links,
      PanelButtonId,
      Permissions,
      STORED_REST,
      Stored,
      Voices,
      Vouched,
      add_presences,
      add_voices,
      button_ids,
      gateway,
      keeps,
      list_fits,
      ready_sessions,
      remember,
      remember_voice,
      synced_list,
      user_key,
      written,
   };

   fn loaded(used: Option<Instant>) -> Stored {
      Stored {
         values: Some(BTreeMap::new()),
         used,
         watched: true,
         ..Stored::default()
      }
   }

   #[test]
   fn stored_data_leaves_memory_when_nobody_uses_it() {
      let mut recent = loaded(Some(Instant::now()));
      assert!(recent.rest().is_some_and(|left| left <= STORED_REST));
      assert!(recent.values.is_some() && recent.watched);
      let mut quiet = loaded(Instant::now().checked_sub(STORED_REST));
      assert_eq!(quiet.rest(), None);
      assert!(quiet.values.is_none() && !quiet.watched);
   }

   #[test]
   fn stored_data_that_is_not_on_the_disk_yet_stays() {
      let changes: [fn(&mut Stored); 3] = [
         |stored| stored.dirty = true,
         |stored| stored.writing = true,
         |stored| stored.failed = true,
      ];
      for change in changes {
         let mut stored = loaded(Instant::now().checked_sub(STORED_REST));
         change(&mut stored);
         assert_eq!(stored.rest(), Some(STORED_REST));
         assert!(stored.values.is_some());
      }
   }

   #[test]
   fn a_response_writer_never_edits_the_tree_an_observer_reads() {
      let mut draft = Draft::new(200, br#"{"content":"hi"}"#.to_vec());
      let seen = draft.doc(false);
      assert!(seen.is_json);
      let second = draft.doc(false);
      assert!(Arc::ptr_eq(&seen.doc, &second.doc), "observers share it");
      let writer = draft.doc(true);
      assert!(
         !Arc::ptr_eq(&seen.doc, &writer.doc),
         "a writer after them gets a copy"
      );
      let writer_ptr = Arc::as_ptr(&writer.doc);
      drop(writer);
      assert_eq!(
         writer_ptr,
         Arc::as_ptr(&draft.doc(true).doc),
         "unretained writers share it"
      );
      let mut draft = Draft::new(200, b"not json".to_vec());
      assert!(!draft.doc(true).is_json);
   }

   #[test]
   fn a_finished_response_writer_keeps_its_snapshot() {
      let mut draft = Draft::new(200, br#"{"content":"accepted"}"#.to_vec());
      let first = Lease::new(&draft.doc(true).doc, true);
      let retained = first.root();
      first.end();
      drop(first);

      let next = Lease::new(&draft.doc(true).doc, true);
      next
         .root()
         .edit(|object| {
            object.insert("content".to_owned(), Json::from("pending"));
         })
         .expect("live writer");
      assert_eq!(
         retained.to_json().as_deref(),
         Some(r#"{"content":"accepted"}"#)
      );
      assert_eq!(
         next.root().to_json().as_deref(),
         Some(r#"{"content":"pending"}"#)
      );
   }

   #[test]
   fn gateway_links_only_vouch_for_surviving_members() {
      let before = r#"{"nested":{"value":"https://old.example","value":["https://kept.example"]}}"#;
      let permissions = Permissions::Declared(std::collections::BTreeSet::new());
      let mut vouched = Vouched::default();
      assert!(
         vouched
            .gateway_added(&permissions, before, r#""https://old.example""#)
            .is_some()
      );
      assert!(
         vouched
            .gateway_added(&permissions, before, r#""https://kept.example""#)
            .is_none()
      );
   }

   #[test]
   fn urls_a_plugin_fetched_from_discord_vouch_for_its_rewrite() {
      let before = r#"[{"content":"https://discord.com/old"}]"#;
      let after = r#"[{"content":"https://refill.example/page"}]"#;
      let permissions = Permissions::Declared(std::collections::BTreeSet::new());
      let mut vouched = Vouched::default();
      assert!(
         vouched.gateway_added(&permissions, before, after).is_some(),
         "a host nothing from Discord carried is refused"
      );
      remember(&Links::scan(
         r#"[{"content":"https://refill.example/page"}]"#,
      ));
      let mut vouched = Vouched::default();
      assert!(vouched.gateway_added(&permissions, before, after).is_none());
      let mut vouched = Vouched::default();
      assert!(
         vouched
            .gateway_added(
               &permissions,
               before,
               r#"[{"content":"https://refill.example/other"}]"#
            )
            .is_some(),
         "only the exact URL Discord sent is vouched for"
      );
   }

   #[test]
   fn a_tree_parses_back_from_its_text() {
      let tree = serde_json::json!({
         "big": u64::MAX,
         "small": i64::MIN,
         "float": 0.1,
         "huge": 1e300,
         "negative_zero": -0.0,
         "text": "\u{0}\u{1f}\"\\/\u{2028}\u{1f600}",
         "nested": [{"id": "1", "list": [], "map": {}}, null, true],
      });
      let back = serde_json::from_str::<Json>(&tree.to_string()).expect("JSON");
      assert_eq!(back, tree);
      assert_eq!(back.to_string(), tree.to_string());
      assert_eq!(written(&tree), Some(tree.to_string()));
   }

   #[test]
   fn the_depth_check_matches_serde_json() {
      for depth in [126, 127] {
         let text = format!("{}{}", "[".repeat(depth), "]".repeat(depth));
         let tree = serde_json::from_str::<Json>(&text).expect("parses");
         assert_eq!(written(&tree).as_deref(), Some(text.as_str()), "{depth} levels");
      }
      let mut tree = Json::Null;
      for _ in 0..128 {
         tree = Json::Array(vec![tree]);
      }
      let text = tree.to_string();
      assert!(serde_json::from_str::<Json>(&text).is_err());
      assert_eq!(written(&tree), None);
   }

   fn ids(pairs: &[(u32, u64)]) -> Vec<PanelButtonId> {
      pairs.iter().map(|&(tag, id)| PanelButtonId { tag, id }).collect()
   }

   #[test]
   fn buttons_keep_their_ids_across_redraws() {
      let mut next = 100;
      let mut fresh = || {
         next += 1;
         next
      };
      let held = button_ids(&[0, 1, 2, 3], &[], &mut fresh);
      assert_eq!(held, ids(&[(0, 101), (1, 102), (2, 103), (3, 104)]));
      assert_eq!(button_ids(&[0, 1, 2, 3], &held, &mut fresh), held);
      assert_eq!(
         button_ids(&[1, 2, 3], &held, &mut fresh),
         ids(&[(1, 102), (2, 103), (3, 104)])
      );
      assert_eq!(
         button_ids(&[5, 0, 0], &ids(&[(0, 101), (0, 107)]), &mut fresh),
         ids(&[(5, 105), (0, 101), (0, 107)])
      );
   }

   #[test]
   fn late_plugins_get_the_newest_presence_of_each_friend() {
      let parse = |text: &str| serde_json::from_str::<Json>(text).unwrap();
      let ready = parse(
         r#"{"merged_presences":{"guilds":[],"friends":[{"user_id":"1","status":"online"},{"user_id":"2","status":"dnd"}]}}"#,
      );
      let mut presences = BTreeMap::new();
      let mut fresh = ready.clone();
      add_presences(&mut fresh, &presences);
      assert_eq!(fresh, ready);
      for (user, status) in [("1", "offline"), ("3", "idle")] {
         let presence = parse(&format!(r#"{{"user_id":"{user}","status":"{status}"}}"#));
         assert_eq!(user_key(&presence).as_deref(), Some(user));
         presences.insert(user.to_owned(), presence.to_string().into());
      }
      add_presences(&mut fresh, &presences);
      let states = fresh["merged_presences"]["friends"]
         .as_array()
         .unwrap()
         .iter()
         .map(|friend| format!("{} {}", friend["user_id"].as_str().unwrap(), friend["status"].as_str().unwrap()))
         .collect::<Vec<_>>();
      assert_eq!(states, ["2 dnd", "1 offline", "3 idle"]);
   }

   #[test]
   fn late_plugins_get_the_newest_calls() {
      let parse = |text: &str| serde_json::from_str::<Json>(text).unwrap();
      let ready = parse(
         r#"{"guilds":[{"id":"10","voice_states":[{"user_id":"1","channel_id":"100"},{"user_id":"2","channel_id":"100"}]},{"id":"20"}]}"#,
      );
      let mut voices = Voices::new();
      let mut fresh = ready.clone();
      add_voices(&mut fresh, &voices);
      assert_eq!(fresh, ready);
      for state in [
         r#"{"guild_id":"10","user_id":"1","channel_id":null}"#,
         r#"{"guild_id":"20","user_id":"1","channel_id":"200"}"#,
         r#"{"guild_id":"30","user_id":"4","channel_id":"300","self_stream":true}"#,
         r#"{"guild_id":"40","user_id":"4","channel_id":null}"#,
         r#"{"user_id":"3","channel_id":"900"}"#,
         r#"{"user_id":"5","channel_id":null}"#,
      ] {
         remember_voice(&mut voices, &parse(state));
      }
      add_voices(&mut fresh, &voices);
      let users = |states: &Json| {
         states
            .as_array()
            .unwrap()
            .iter()
            .map(|state| state["user_id"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
      };
      let guilds = fresh["guilds"].as_array().unwrap();
      assert_eq!(guilds.len(), 3);
      assert_eq!(users(&guilds[0]["voice_states"]), ["2"]);
      assert_eq!(users(&guilds[1]["voice_states"]), ["1"]);
      assert_eq!(guilds[2]["id"], "30");
      assert_eq!(guilds[2]["voice_states"][0]["self_stream"], true);
      assert_eq!(users(&fresh["voice_states"]), ["3"]);
   }

   #[test]
   fn own_sessions_come_out_of_ready() {
      let ready = r#"{"v":9,"guilds":[{"id":"1"}],"sessions":[{"session_id":"all","status":"dnd"}]}"#;
      let sessions = ready_sessions(ready).unwrap();
      assert_eq!(sessions[0]["status"], "dnd");
      assert_eq!(ready_sessions(r#"{"v":9}"#), None);
      assert_eq!(ready_sessions(r#"{"sessions":{}}"#), None);
   }

   #[test]
   fn only_member_list_syncs_are_kept_one_per_list_and_range() {
      let sync = r#"{"guild_id":"1","id":"everyone","ops":[{"op":"SYNC","range":[0,99],"items":[]}]}"#;
      let update = r#"{"guild_id":"1","id":"everyone","ops":[{"op":"UPDATE","index":3,"item":{}}]}"#;
      assert!(keeps("GUILD_MEMBER_LIST_UPDATE", sync));
      assert!(!keeps("GUILD_MEMBER_LIST_UPDATE", update));
      assert!(keeps("READY_SUPPLEMENTAL", "{}"));
      assert!(!keeps("PRESENCE_UPDATE", sync));
      assert!(keeps("PRESENCE_UPDATE", r#"{"user":{"id":"1"},"status":"idle"}"#));
      assert_eq!(synced_list(update), None);
      let first = synced_list(sync).unwrap();
      assert_eq!(first.list, r#""1"/"everyone"/[0,99]"#);
      assert_eq!(first.guild, Some(1));
      let later = r#"{"guild_id":"1","id":"everyone","ops":[{"op":"SYNC","range":[100,199],"items":[]}]}"#;
      assert_ne!(Some(&first), synced_list(later).as_ref());
      assert_eq!(Some(first), synced_list(sync));
   }

   #[test]
   fn a_kept_list_is_only_read_for_its_own_server() {
      let sync = r#"{"guild_id":"1","id":"everyone","ops":[{"op":"SYNC","range":[0,99],"items":[]}]}"#;
      let guild = synced_list(sync).unwrap().guild;
      let filter = |guild| gateway::Filter { channel: None, guild, author: None };
      assert!(list_fits(&filter(None), guild));
      assert!(list_fits(&filter(Some(1)), guild));
      assert!(!list_fits(&filter(Some(2)), guild));
      assert!(!list_fits(&filter(Some(2)), None));
   }
}

static IMAGE_ZOOM_OWNER: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

static VOLUME_BOOST_OWNER: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);


pub fn volume_boost_stopped(name: &str) {
   let mut owner = VOLUME_BOOST_OWNER.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
   if owner.as_deref() == Some(name) {
      *owner = None;
      drop(owner);
      if let Some(platform) = crate::platform() {
         platform.set_volume_boost(1.0);
      }
   }
}

pub fn image_zoom_stopped(name: &str) {
   let mut owner = IMAGE_ZOOM_OWNER.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
   if owner.as_deref() == Some(name) {
      *owner = None;
      drop(owner);
      if let Some(platform) = crate::platform() {
         platform.set_image_zoom(None);
      }
   }
}

fn badge_as_text(badge: ui::Badge) -> Made {
   Made::Component(ui::Component::Text(ui::Text {
      value: badge.text,
      style: ui::TextStyle::Label,
      color: badge.color,
   }))
}
