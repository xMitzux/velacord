mod crypto;
mod dialog;
mod traces;

use std::{
   any::Any,
   cell::{
      Cell,
      RefCell,
   },
   collections::{
      BTreeMap,
      BTreeSet,
   },
};

use exports::velacord::plugin::{
   discord_write_handler::RequestVerdict,
   rewrite_handler::Verdict,
   ui_handler::Event,
};
use velacord::plugin::{
   discord::{
      Endpoint,
      Interceptor,
      Method,
      Pattern,
      Request,
      Response,
      Route,
   },
   discord_write::{
      intercept_requests,
      intercept_responses,
   },
   entities::{
      Body,
      MessageFlags,
   },
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::{
      current_user,
      defer,
      now,
      sleep,
   },
   json::{
      Kind as JsonKind,
      Value as Json,
   },
   lists::{
      Rules,
      SideList,
      rules_for,
   },
   log::{
      Level,
      write,
   },
   navigation::open_link,
   rewrite::intercept,
   settings::{
      Choice as SettingChoice,
      Kind,
      Select,
      Spec,
      SwitchSpec,
      Value,
      define,
      get,
   },
   storage,
   system::{
      CaptureShield,
      Cover,
      CoverLook,
      SystemError,
      LoadingCover,
      add_global_shortcut,
      bring_to_front,
      clear_image_cache,
      hide_from_capture,
      idle_ms,
      random_bytes,
      running_programs,
      show_cover,
      window_focused,
      window_minimized,
   },
   types::{
      Icon,
      Place,
   },
   ui::{
      Action,
      Choice,
      MenuAction,
      MenuTarget,
      Shortcut,
      add_menu_action,
      add_shortcut,
      current_place,
      toast,
   },
};
use velacord_sdk::{
   Api,
   Event as GatewayEvent,
};

use crate::{
   crypto::{
      from_b64,
      pin_hash,
      same,
      tag_of,
      to_b64,
   },
   dialog::{
      Done,
      Mode,
   },
};

const UNLOCK_HOTKEY: &str = "unlockHotkey";
const PANIC_HOTKEY: &str = "panicHotkey";
const AUTO_PROTECT_PROGRAMS: &str = "autoProtectPrograms";
const WATCH_PROGRAMS: &str = "watchPrograms";
const AUTO_LOCK_MINUTES: &str = "autoLockMinutes";
const LOCK_WHEN_HIDDEN: &str = "lockWhenHidden";
const CAPTURE_PROTECTION: &str = "captureProtection";
const DECOY: &str = "decoy";
const DECOY_TEXT: &str = "decoyText";
const SAFE_PATH: &str = "safePath";
const PC_CHECK_MODE: &str = "pcCheckMode";
const CLEAR_CACHE_ON_LOCK: &str = "clearCacheOnLock";
const ABOUT_PROTECTION: &str = "aboutProtection";
const ABOUT_PIN: &str = "aboutPin";

const DEFAULT_UNLOCK: &str = "Control+Alt+G";
const DEFAULT_PANIC: &str = "Control+Alt+H";
const DEFAULT_DECOY_TEXT: &str = "Nothing new here, talk later 👍";
const DEFAULT_SAFE_PATH: &str = "/channels/@me";
const DEFAULT_WATCHED: &[&str] = &[
   "FiveM.exe",
   "FiveM_GTAProcess.exe",
   "FiveM_b2944_GTAProcess.exe",
   "FiveM_b3095_GTAProcess.exe",
   "FiveM_b3258_GTAProcess.exe",
   "obs64.exe",
   "obs32.exe",
   "Streamlabs OBS.exe",
   "AnyDesk.exe",
   "TeamViewer.exe",
   "rustdesk.exe",
   "ShareX.exe",
   "Lightshot.exe",
   "Snagit32.exe",
   "Gyazo.exe",
   "Medal.exe",
   "NVIDIA Share.exe",
   "ScreenRec.exe",
   "Bandicam.exe",
];

const STATE_KEY: &str = "state";
const KEY_KEY: &str = "key";
const TICK_MS: u32 = 1000;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Inert,
   Loop,
   Unlock,
   Panic,
   Cover,
   PinRoot,
   PinInput,
   PinRepeat,
   PinCancel,
   PinSubmit,
   AddPerson,
   RemovePerson,
   AddGroup,
   RemoveGroup,
   AddServer,
   RemoveServer,
   Created,
   Updated,
   Typing,
   Reaction,
   Reactions,
   ChannelCreated,
   FriendAdded,
   GuildCreated,
   Ready,
   MessagesGet,
   MentionsGet,
   Science,
}

#[derive(Default, Clone)]
struct Stored {
   salt:     Option<String>,
   pin_hash: Option<String>,
   tags:     Vec<String>,
   active:   bool,
}

#[derive(Default)]
struct State {
   stored:           Stored,
   key:              Option<Vec<u8>>,
   hidden:           BTreeSet<u64>,
   private:          BTreeMap<u64, Vec<u64>>,
   groups:           BTreeSet<u64>,
   friends:          BTreeSet<u64>,
   server_channels:  BTreeMap<u64, u64>,
   removed_channels: BTreeMap<u64, String>,
   removed_friends:  BTreeMap<u64, String>,
   rules:            Option<Rules>,
   hooks:            Vec<Subscription>,
   interceptors:     Vec<Interceptor>,
   menus:            Vec<Action>,
   shortcuts:        Vec<Box<dyn Any>>,
   shield:           Option<CaptureShield>,
   cover:            Option<Cover>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
   static LOCKED: Cell<bool> = const { Cell::new(true) };
   static LAST_ACTIVITY: Cell<u64> = const { Cell::new(0) };
   static WAS_MINIMIZED: Cell<bool> = const { Cell::new(false) };
}

fn locked() -> bool {
   LOCKED.get()
}

fn switch(key: &str, title: &str, description: &str, default: bool) -> Spec {
   Spec {
      key:         key.to_owned(),
      title:       title.to_owned(),
      description: Some(description.to_owned()),
      kind:        Kind::Switch(SwitchSpec {
         default,
         holds: None,
      }),
   }
}

fn text(key: &str, title: &str, description: &str, default: &str) -> Spec {
   Spec {
      key:         key.to_owned(),
      title:       title.to_owned(),
      description: Some(description.to_owned()),
      kind:        Kind::Text(default.to_owned()),
   }
}

fn option(value: &str, label: &str) -> SettingChoice {
   SettingChoice {
      value: value.to_owned(),
      label: label.to_owned(),
   }
}

fn about_specs() -> Vec<Spec> {
   let has_pin = has_pin();
   let count = STATE.with_borrow(|state| state.hidden.len());
   let status = if !has_pin {
      "No PIN set yet.".to_owned()
   } else if locked() {
      "🔒 Protection is ON. Protected chats are hidden.".to_owned()
   } else {
      format!("🔓 Protection is OFF · {count} chats, servers or people protected (visible until you turn it on).")
   };
   let muted = format!(
      "Right-click a chat, group, server or person → \"Hide with Hidden Chats\". {} turns protection on (instantly) and off (with your PIN). Panic: {}. Nothing turns on by itself unless you enable it below. Only affects Discord on this PC; your phone and the people you chat with notice nothing.",
      text_setting(UNLOCK_HOTKEY, DEFAULT_UNLOCK),
      text_setting(PANIC_HOTKEY, DEFAULT_PANIC),
   );
   let mut specs = vec![Spec {
      key:         ABOUT_PROTECTION.to_owned(),
      title:       if locked() { "Turn protection off" } else { "Turn protection on" }.to_owned(),
      description: Some(format!("{status}\n{muted}")),
      kind:        Kind::Button(None),
   }];
   if !has_pin || !locked() {
      specs.push(Spec {
         key:         ABOUT_PIN.to_owned(),
         title:       if has_pin { "Change PIN" } else { "Set PIN" }.to_owned(),
         description: None,
         kind:        Kind::Button(None),
      });
   }
   specs
}

fn define_settings() {
   let mut specs = about_specs();
   specs.extend([
      text(
         UNLOCK_HOTKEY,
         "Protection hotkey",
         "Press once to turn protection on (instantly, no PIN). Press again to enter your PIN and turn it off. On Windows it also works while Discord is in the background. Format like Control+Alt+G.",
         DEFAULT_UNLOCK,
      ),
      text(
         PANIC_HOTKEY,
         "Panic hotkey",
         "Turns protection on, leaves any protected chat and shows the decoy (the decoy needs Windows).",
         DEFAULT_PANIC,
      ),
      switch(
         AUTO_PROTECT_PROGRAMS,
         "Protect when programs run",
         "Turn protection on as soon as one of the programs below is running. Off by default (hotkey only).",
         false,
      ),
      text(
         WATCH_PROGRAMS,
         "Programs to watch",
         "Programs for the option above, separated by commas.",
         &DEFAULT_WATCHED.join(", "),
      ),
      Spec {
         key:         AUTO_LOCK_MINUTES.to_owned(),
         title:       "Auto lock after minutes".to_owned(),
         description: Some(
            "Turn protection on after this many minutes without mouse or keyboard input in Discord (0 = never, the default)."
               .to_owned(),
         ),
         kind:        Kind::Number(0.0),
      },
      switch(
         LOCK_WHEN_HIDDEN,
         "Lock when minimized",
         "Windows only. Turn protection on as soon as Discord is minimized. Off by default.",
         false,
      ),
      switch(
         CAPTURE_PROTECTION,
         "Capture protection",
         "Windows only. While protection is off, Discord shows up black in screenshots, recordings, screen shares and remote desktop tools. Off by default.",
         false,
      ),
      Spec {
         key:         DECOY.to_owned(),
         title:       "Decoy".to_owned(),
         description: Some(
            "Windows only. What the panic hotkey shows. On other systems it only turns protection on. To close it, type your PIN (nothing is shown) and press Enter."
               .to_owned(),
         ),
         kind:        Kind::Select(Select {
            options: vec![
               option("loading", "Fake loading screen (\"Discord is updating…\")"),
               option("text", "Harmless text"),
               option("none", "None, just turn protection on"),
            ],
            default: "loading".to_owned(),
         }),
      },
      text(
         DECOY_TEXT,
         "Decoy text",
         "Text for the \"Harmless text\" decoy.",
         DEFAULT_DECOY_TEXT,
      ),
      text(
         SAFE_PATH,
         "Safe place",
         "Where Discord switches to if a protected chat is open when protection turns on.",
         DEFAULT_SAFE_PATH,
      ),
      switch(
         PC_CHECK_MODE,
         "PC check mode",
         "For PC checks where Discord has to stay open: while protection is on, messages, mentions and typing of protected chats are kept out of Discord's lists, the image cache is cleared and their IDs are removed from Discord's log files. This lowers what is left on this PC, but it can't promise that nothing is left. New messages there are not lost, they load when you open the chat after turning protection off.",
         true,
      ),
      switch(
         CLEAR_CACHE_ON_LOCK,
         "Clear image cache on lock",
         "Clear Discord's image cache when protection turns on (images load once more afterwards).",
         false,
      ),
   ]);
   define(&specs);
}

fn flag(key: &str, default: bool) -> bool {
   match get(key) {
      Value::Switch(on) => on,
      _ => default,
   }
}

fn text_setting(key: &str, default: &str) -> String {
   match get(key) {
      Value::Text(text) => text,
      _ => default.to_owned(),
   }
}

fn number_setting(key: &str) -> f64 {
   match get(key) {
      Value::Number(number) => number,
      _ => 0.0,
   }
}

fn pc_check_on() -> bool {
   locked() && flag(PC_CHECK_MODE, true)
}

fn json_text(text: &str) -> String {
   let mut out = String::from("\"");
   let mut rest = text;
   while let Some(at) = rest.find(|letter: char| letter < ' ' || matches!(letter, '"' | '\\')) {
      let (plain, special) = rest.split_at(at);
      out += plain;
      out += &match special.as_bytes()[0] {
         byte @ (b'"' | b'\\') => format!("\\{}", char::from(byte)),
         b'\n' => "\\n".to_owned(),
         byte => format!("\\u{byte:04x}"),
      };
      rest = &special[1..];
   }
   out + rest + "\""
}

fn optional_text(text: Option<&String>) -> String {
   text.map_or_else(|| "null".to_owned(), |text| json_text(text))
}

fn save() {
   let stored = STATE.with_borrow(|state| state.stored.clone());
   let tags = stored
      .tags
      .iter()
      .map(|tag| json_text(tag))
      .collect::<Vec<_>>()
      .join(",");
   let json = format!(
      "{{\"salt\":{},\"pinHash\":{},\"tags\":[{tags}],\"active\":{}}}",
      optional_text(stored.salt.as_ref()),
      optional_text(stored.pin_hash.as_ref()),
      stored.active,
   );
   if let Err(err) = storage::set(STATE_KEY, &json) {
      write(Level::Warn, &format!("saving: {}", err.name()));
      toast("Hidden Chats couldn't save your changes");
   }
   define_settings();
}

fn load_stored() -> Stored {
   let Some(json) = storage::get(STATE_KEY).and_then(|text| Json::parse(&text)) else {
      return Stored::default();
   };
   Stored {
      salt:     json.get("salt").and_then(|salt| salt.text()),
      pin_hash: json.get("pinHash").and_then(|hash| hash.text()),
      tags:     json
         .get("tags")
         .map(|tags| tags.items().iter().filter_map(Json::text).collect())
         .unwrap_or_default(),
      active:   json.get("active").and_then(|active| active.boolean()).unwrap_or(false),
   }
}

fn load_key() -> Option<Vec<u8>> {
   if let Some(key) = storage::get(KEY_KEY)
      .and_then(|text| Json::parse(&text))
      .and_then(|value| value.text())
      .and_then(|text| from_b64(&text))
      .filter(|key| key.len() == 32)
   {
      return Some(key);
   }
   let key = random_bytes(32);
   if key.len() != 32 {
      return None;
   }
   storage::set(KEY_KEY, &json_text(&to_b64(&key))).ok()?;
   Some(key)
}

fn has_pin() -> bool {
   STATE.with_borrow(|state| state.stored.pin_hash.is_some())
}

pub async fn set_pin(pin: &str) {
   let salt = random_bytes(16);
   let hash = pin_hash(pin, &salt).await;
   STATE.with_borrow_mut(|state| {
      state.stored.salt = Some(to_b64(&salt));
      state.stored.pin_hash = Some(hash);
   });
   save();
}

pub async fn check_pin(pin: &str) -> bool {
   let Some((salt, stored)) = STATE.with_borrow(|state| {
      Some((from_b64(state.stored.salt.as_ref()?)?, state.stored.pin_hash.clone()?))
   }) else {
      return false;
   };
   let hash = pin_hash(pin, &salt).await;
   same(&hash, &stored)
}

fn hidden_id(id: Option<u64>) -> bool {
   id.is_some_and(|id| STATE.with_borrow(|state| state.hidden.contains(&id)))
}

fn private_hidden_in(state: &State, channel: u64) -> bool {
   state.private.get(&channel).is_some_and(|people| {
      state.hidden.contains(&channel) || people.iter().any(|person| state.hidden.contains(person))
   })
}

fn private_hidden(channel: Option<u64>) -> bool {
   channel.is_some_and(|channel| STATE.with_borrow(|state| private_hidden_in(state, channel)))
}

fn hidden_channel(channel: Option<u64>, guild: Option<u64>) -> bool {
   hidden_id(channel)
      || hidden_id(guild)
      || private_hidden(channel)
      || channel.is_some_and(|channel| STATE.with_borrow(|state| state.server_channels.contains_key(&channel)))
}

fn hidden_private_channels() -> Vec<u64> {
   STATE.with_borrow(|state| {
      state
         .private
         .keys()
         .copied()
         .filter(|&channel| private_hidden_in(state, channel))
         .collect()
   })
}

fn match_ids(ids: &[u64]) -> bool {
   STATE.with_borrow_mut(|state| {
      let Some(key) = state.key.clone() else {
         return false;
      };
      if state.stored.tags.is_empty() {
         return false;
      }
      let mut found = false;
      for &id in ids {
         if state.hidden.contains(&id) {
            continue;
         }
         if state.stored.tags.contains(&tag_of(&key, id)) {
            state.hidden.insert(id);
            found = true;
         }
      }
      found
   })
}

async fn load_candidates() {
   let (private, groups) = traces::private_channels().await;
   let guilds = traces::guild_ids().await;
   let friends = traces::friend_ids().await;
   let mut all = guilds;
   all.extend(private.keys().copied());
   all.extend(friends.iter().copied());
   STATE.with_borrow_mut(|state| {
      state.private = private;
      state.groups = groups;
      state.friends = friends;
   });
   all.sort_unstable();
   all.dedup();
   match_ids(&all);
}

fn apply_servers() {
   STATE.with_borrow(|state| {
      let Some(rules) = state.rules.as_ref() else {
         return;
      };
      let ids = if locked() {
         state.hidden.iter().copied().collect::<Vec<_>>()
      } else {
         Vec::new()
      };
      if let Err(err) = rules.hide(&ids) {
         write(Level::Warn, &format!("hiding servers: {}", err.name()));
      }
   });
}

async fn refresh_server_channels() {
   let guilds = STATE.with_borrow(|state| state.hidden.iter().copied().collect::<Vec<_>>());
   let channels = traces::server_channels(&guilds).await;
   STATE.with_borrow_mut(|state| state.server_channels = channels);
}

async fn apply_state() {
   refresh_server_channels().await;
   apply_servers();
   if locked() {
      traces::remove_private(&hidden_private_channels()).await;
      let friends = STATE.with_borrow(|state| {
         state
            .friends
            .iter()
            .copied()
            .filter(|friend| state.hidden.contains(friend))
            .collect::<Vec<_>>()
      });
      traces::remove_friends(&friends).await;
   } else {
      traces::restore_private();
   }
   define_settings();
}

fn safe_link() -> String {
   let path = text_setting(SAFE_PATH, DEFAULT_SAFE_PATH);
   let path = path.trim();
   let path = if path.is_empty() { DEFAULT_SAFE_PATH } else { path };
   if path.starts_with("http") || path.starts_with("discord:") {
      path.to_owned()
   } else {
      format!("https://discord.com/{}", path.trim_start_matches('/'))
   }
}

fn leave_hidden() {
   let place = current_place();
   if hidden_channel(place.channel, place.guild)
      && let Err(err) = open_link(&safe_link())
   {
      write(Level::Info, &format!("leaving a protected chat: {}", err.name()));
   }
}

async fn lock(notice: Option<String>) {
   if locked() {
      return;
   }
   LOCKED.set(true);
   STATE.with_borrow_mut(|state| state.stored.active = true);
   save();
   leave_hidden();
   if flag(CAPTURE_PROTECTION, false) {
      STATE.with_borrow_mut(|state| state.shield = None);
   }
   if let Some(notice) = notice {
      toast(&notice);
   }
   apply_state().await;
   if flag(CLEAR_CACHE_ON_LOCK, false) || flag(PC_CHECK_MODE, true) {
      if let Err(err) = clear_image_cache().await {
         write(Level::Info, &format!("image cache: {}", err.name()));
      }
   }
   if flag(PC_CHECK_MODE, true) {
      traces::forget_messages().await;
      traces::scrub().await;
   }
}

async fn unlock() {
   LOCKED.set(false);
   STATE.with_borrow_mut(|state| state.stored.active = false);
   save();
   LAST_ACTIVITY.set(now());
   if flag(CAPTURE_PROTECTION, false) {
      shield_on();
   }
   apply_state().await;
}

fn shield_on() {
   match hide_from_capture() {
      Ok(shield) => STATE.with_borrow_mut(|state| state.shield = Some(shield)),
      Err(err) => write(Level::Warn, &format!("capture protection: {}", err.name())),
   }
}

async fn unlocked() {
   unlock().await;
   toast("🔓 Protection off. Everything is visible again.");
}

fn open_hidden_chats() {
   if !locked() {
      return;
   }
   if !has_pin() {
      dialog::ask(Mode::Set, Done::Unlocked);
      return;
   }
   bring_to_front();
   dialog::ask(Mode::Unlock, Done::Unlocked);
}

async fn toggle_protection() {
   if locked() {
      open_hidden_chats();
      return;
   }
   let count = STATE.with_borrow(|state| state.hidden.len());
   lock(Some(format!("🔒 Protection on. {count} hidden."))).await;
}

fn decoy_choice() -> String {
   text_setting(DECOY, "loading")
}

fn show_decoy() {
   let choice = decoy_choice();
   if STATE.with_borrow(|state| state.cover.is_some()) || choice == "none" || !has_pin() {
      return;
   }
   let look = if choice == "text" {
      CoverLook::Text(text_setting(DECOY_TEXT, DEFAULT_DECOY_TEXT))
   } else {
      CoverLook::Loading(LoadingCover {
         title:  "Discord is updating…".to_owned(),
         detail: "This may take a moment.".to_owned(),
      })
   };
   match show_cover(Hook::Cover.into(), &look) {
      Ok(cover) => STATE.with_borrow_mut(|state| state.cover = Some(cover)),
      Err(err) => write(Level::Warn, &format!("decoy: {}", err.name())),
   }
}

async fn panic() {
   lock(None).await;
   leave_hidden();
   if decoy_choice() != "none" && !has_pin() {
      toast("Decoy skipped. Set a PIN first.");
      return;
   }
   show_decoy();
}

fn parse_hotkey(text: &str) -> Option<Shortcut> {
   let mut shortcut = Shortcut {
      key:   String::new(),
      ctrl:  false,
      shift: false,
      alt:   false,
   };
   for part in text.split('+').map(str::trim) {
      if part.is_empty() {
         return None;
      }
      match part.to_ascii_lowercase().as_str() {
         "ctrl" | "control" | "commandorcontrol" | "cmdorctrl" => shortcut.ctrl = true,
         "shift" => shortcut.shift = true,
         "alt" | "option" => shortcut.alt = true,
         key if shortcut.key.is_empty() => shortcut.key = key.to_owned(),
         _ => return None,
      }
   }
   (!shortcut.key.is_empty()).then_some(shortcut)
}

fn add_hotkey(tag: u32, shortcut: &Shortcut) -> Result<Box<dyn Any>, String> {
   match add_global_shortcut(tag, shortcut) {
      Ok(hotkey) => Ok(Box::new(hotkey)),
      Err(SystemError::NotOnThisPlatform) => {
         add_shortcut(tag, shortcut)
            .map(|hotkey| Box::new(hotkey) as Box<dyn Any>)
            .map_err(|err| err.name().to_owned())
      },
      Err(err) => Err(err.name().to_owned()),
   }
}

fn bind_hotkeys() {
   STATE.with_borrow_mut(|state| state.shortcuts.clear());
   let mut failed = Vec::new();
   let mut held = Vec::new();
   for (hook, key, default) in [
      (Hook::Unlock, UNLOCK_HOTKEY, DEFAULT_UNLOCK),
      (Hook::Panic, PANIC_HOTKEY, DEFAULT_PANIC),
   ] {
      let accelerator = text_setting(key, default).trim().to_owned();
      if accelerator.is_empty() {
         continue;
      }
      match parse_hotkey(&accelerator).map(|shortcut| add_hotkey(hook.into(), &shortcut)) {
         Some(Ok(shortcut)) => held.push(shortcut),
         Some(Err(err)) => {
            write(Level::Info, &format!("hotkey {accelerator}: {err}"));
            failed.push(accelerator);
         },
         None => failed.push(accelerator),
      }
   }
   STATE.with_borrow_mut(|state| state.shortcuts = held);
   if !failed.is_empty() {
      toast(&format!("Hidden Chats: the hotkey {} is not available", failed.join(", ")));
   }
}

async fn watch_programs() {
   if locked() || !flag(AUTO_PROTECT_PROGRAMS, false) {
      return;
   }
   let names = text_setting(WATCH_PROGRAMS, &DEFAULT_WATCHED.join(", "))
      .split(',')
      .map(|name| name.trim().to_owned())
      .filter(|name| !name.is_empty())
      .collect::<Vec<_>>();
   if let Some(found) = running_programs(&names).first() {
      lock(Some(format!("🔒 Protection on: {found} is running"))).await;
   }
}

fn note_activity() {
   if window_focused() == Some(true)
      && let Some(idle) = idle_ms()
   {
      let at = now().saturating_sub(u64::from(idle));
      if at > LAST_ACTIVITY.get() {
         LAST_ACTIVITY.set(at);
      }
   }
}

async fn run_loop() {
   let mut ticks: u64 = 0;
   loop {
      sleep(TICK_MS).await;
      ticks += 1;
      let minimized = window_minimized() == Some(true);
      let became_hidden = minimized && !WAS_MINIMIZED.get();
      WAS_MINIMIZED.set(minimized);
      if became_hidden && flag(LOCK_WHEN_HIDDEN, false) {
         lock(None).await;
      }
      note_activity();
      if ticks.is_multiple_of(15) {
         let minutes = number_setting(AUTO_LOCK_MINUTES);
         #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "minutes are a small setting")]
         let limit = (minutes * 60_000.0) as u64;
         if !locked() && minutes > 0.0 && now().saturating_sub(LAST_ACTIVITY.get()) > limit {
            lock(Some("🔒 Protection on: no activity".to_owned())).await;
         }
      }
      if ticks.is_multiple_of(5) {
         watch_programs().await;
      }
      if ticks.is_multiple_of(60) && pc_check_on() {
         traces::scrub().await;
      }
   }
}

async fn change(id: u64, hide: bool) {
   let Some(key) = STATE.with_borrow(|state| state.key.clone()) else {
      toast("Hidden Chats couldn't start.");
      return;
   };
   let tag = tag_of(&key, id);
   STATE.with_borrow_mut(|state| {
      if hide {
         state.hidden.insert(id);
         if !state.stored.tags.contains(&tag) {
            state.stored.tags.push(tag);
         }
      } else {
         state.hidden.remove(&id);
         state.stored.tags.retain(|known| *known != tag);
      }
   });
   save();
   apply_state().await;
   toast(&if !hide {
      "No longer protected.".to_owned()
   } else if locked() {
      "Protected and hidden.".to_owned()
   } else {
      format!(
         "Protected. It disappears when you turn protection on with {}.",
         text_setting(UNLOCK_HOTKEY, DEFAULT_UNLOCK)
      )
   });
}

pub async fn finish(done: Done) {
   match done {
      Done::Unlocked => unlocked().await,
      Done::PinSaved => toast("PIN saved."),
      Done::Change(id, hide) => change(id, hide).await,
   }
}

fn menu_row(label: &str, icon: &str) -> MenuAction {
   MenuAction {
      row:         Choice {
         label:  label.to_owned(),
         icon:   Some(Icon::Mana(icon.to_owned())),
         danger: false,
      },
      priority:    0,
      conditional: true,
      children:    Vec::new(),
   }
}

const HIDE: (&str, &str) = ("Hide with Hidden Chats", "Lock");
const SHOW: (&str, &str) = ("Stop hiding (Hidden Chats)", "LockUnlocked");

fn add_menus() -> Vec<Action> {
   [
      (Hook::AddPerson, MenuTarget::User, HIDE),
      (Hook::RemovePerson, MenuTarget::User, SHOW),
      (Hook::AddGroup, MenuTarget::Channel, HIDE),
      (Hook::RemoveGroup, MenuTarget::Channel, SHOW),
      (Hook::AddServer, MenuTarget::Guild, HIDE),
      (Hook::RemoveServer, MenuTarget::Guild, SHOW),
   ]
   .into_iter()
   .filter_map(|(hook, target, (label, icon))| {
      add_menu_action(hook.into(), target, &menu_row(label, icon))
         .inspect_err(|err| write(Level::Info, &format!("no menu row: {}", err.name())))
         .ok()
   })
   .collect()
}

fn add_hooks() -> Vec<Subscription> {
   let all = Filter {
      channel: None,
      guild:   None,
      author:  None,
   };
   let mut hooks = Vec::new();
   for (hook, event) in [
      (Hook::Created, GatewayEvent::MessageCreate.name()),
      (Hook::Updated, GatewayEvent::MessageUpdate.name()),
      (Hook::Typing, GatewayEvent::TypingStart.name()),
      (Hook::Reaction, "MESSAGE_REACTION_ADD"),
      (Hook::Reactions, "MESSAGE_REACTION_ADD_MANY"),
      (Hook::ChannelCreated, GatewayEvent::ChannelCreate.name()),
      (Hook::FriendAdded, GatewayEvent::RelationshipAdd.name()),
      (Hook::GuildCreated, GatewayEvent::GuildCreate.name()),
   ] {
      match intercept(hook.into(), event, all) {
         Ok(subscription) => hooks.push(subscription),
         Err(err) => write(Level::Info, &format!("no {event}: {err:?}")),
      }
   }
   match subscribe(Hook::Ready.into(), GatewayEvent::Ready.name(), all) {
      Ok(subscription) => hooks.push(subscription),
      Err(err) => write(Level::Info, &format!("no READY: {err:?}")),
   }
   hooks
}

fn add_interceptors() -> Vec<Interceptor> {
   vec![
      intercept_responses(Hook::MessagesGet.into(), &Route {
         method:   Some(Method::Get),
         endpoint: Api::Messages.into(),
      }),
      intercept_responses(Hook::MentionsGet.into(), &Route {
         method:   Some(Method::Get),
         endpoint: Endpoint::Path(Pattern {
            prefix: "/users/@me/mentions".to_owned(),
            suffix: None,
         }),
      }),
      intercept_requests(Hook::Science.into(), &Route {
         method:   Some(Method::Post),
         endpoint: Endpoint::Path(Pattern {
            prefix: "/science".to_owned(),
            suffix: None,
         }),
      }),
   ]
}

fn message_place(payload: &Payload, json: &Json) -> (Option<u64>, Option<u64>) {
   let channel = payload.channel().or_else(|| {
      json
         .get("message")
         .and_then(|message| message.get("channel_id"))
         .and_then(|id| id.unsigned())
   });
   (channel, payload.guild())
}

fn new_dm_from_hidden(json: &Json, channel: Option<u64>) -> bool {
   let Some(channel) = channel else {
      return false;
   };
   if json.get("guild_id").is_some_and(|guild| guild.kind() != JsonKind::Null) {
      return false;
   }
   let author = json.get("author").and_then(|author| author.get("id")).and_then(|id| id.unsigned());
   if !hidden_id(author) || author == current_user() {
      return false;
   }
   STATE.with_borrow_mut(|state| {
      let people = state.private.entry(channel).or_default();
      if let Some(author) = author
         && !people.contains(&author)
      {
         people.push(author);
      }
   });
   true
}

fn on_message(payload: &Payload) -> Verdict {
   let json = payload.json();
   let (channel, guild) = message_place(payload, &json);
   let hidden = hidden_channel(channel, guild) || new_dm_from_hidden(&json, channel);
   if !hidden {
      return Verdict::Keep;
   }
   if let Some(message) = payload.message() {
      if let Err(err) = message.set_flags(message.flags() | MessageFlags::SUPPRESS_NOTIFICATIONS) {
         write(Level::Warn, &format!("silencing a protected chat: {err:?}"));
      }
   }
   if locked() && (private_hidden(channel) || flag(PC_CHECK_MODE, true)) {
      Verdict::Drop
   } else {
      Verdict::Keep
   }
}

fn on_carrier(payload: &Payload) -> Verdict {
   if !locked() {
      return Verdict::Keep;
   }
   let json = payload.json();
   let (channel, guild) = message_place(payload, &json);
   if hidden_channel(channel, guild) && (private_hidden(channel) || flag(PC_CHECK_MODE, true)) {
      Verdict::Drop
   } else {
      Verdict::Keep
   }
}

fn on_channel(payload: &Payload) -> Verdict {
   let json = payload.json();
   let Some(id) = payload.id() else {
      return Verdict::Keep;
   };
   let kind = json.get("type").and_then(|kind| kind.unsigned());
   if !matches!(kind, Some(1 | 3)) {
      return Verdict::Keep;
   }
   let people = json
      .get("recipient_ids")
      .map(|ids| ids.items().iter().filter_map(traces::id_of).collect::<Vec<_>>())
      .filter(|ids| !ids.is_empty())
      .or_else(|| {
         json.get("recipients").map(|users| {
            users
               .items()
               .iter()
               .filter_map(|user| user.get("id").as_ref().and_then(traces::id_of))
               .collect()
         })
      })
      .unwrap_or_default();
   STATE.with_borrow_mut(|state| {
      state.private.insert(id, people);
      if kind == Some(3) {
         state.groups.insert(id);
      }
   });
   match_ids(&[id]);
   if locked() && private_hidden(Some(id)) {
      STATE.with_borrow_mut(|state| state.removed_channels.insert(id, json.to_text()));
      return Verdict::Drop;
   }
   Verdict::Keep
}

fn on_friend(payload: &Payload) -> Verdict {
   let json = payload.json();
   let Some(user) = payload.id().or_else(|| json.get("user_id").as_ref().and_then(traces::id_of)) else {
      return Verdict::Keep;
   };
   if json.get("type").and_then(|kind| kind.unsigned()) == Some(traces::FRIEND) {
      STATE.with_borrow_mut(|state| state.friends.insert(user));
   }
   match_ids(&[user]);
   if locked() && hidden_id(Some(user)) {
      STATE.with_borrow_mut(|state| state.removed_friends.insert(user, json.to_text()));
      return Verdict::Drop;
   }
   Verdict::Keep
}

fn on_guild(payload: &Payload) -> Verdict {
   if let Some(id) = payload.id()
      && match_ids(&[id])
   {
      apply_servers();
   }
   Verdict::Keep
}

fn filtered_science(body: &Body) -> Option<String> {
   let ids = STATE.with_borrow(|state| state.hidden.iter().map(u64::to_string).collect::<Vec<_>>());
   if ids.is_empty() {
      return None;
   }
   let json = Json::parse(&body.text()?)?;
   let events = json.get("events")?;
   if events.kind() != JsonKind::Array {
      return None;
   }
   let all = events.items();
   let kept = all
      .iter()
      .map(Json::to_text)
      .filter(|event| !ids.iter().any(|id| event.contains(id.as_str())))
      .collect::<Vec<_>>();
   if kept.len() == all.len() {
      return None;
   }
   json.set("events", &format!("[{}]", kept.join(","))).then(|| json.to_text())
}

fn filtered_mentions(body: &Body) -> Option<String> {
   let list = Json::parse(&body.text()?)?;
   if list.kind() != JsonKind::Array {
      return None;
   }
   let all = list.items();
   let kept = all
      .iter()
      .filter(|message| {
         let channel = message.get("channel_id").as_ref().and_then(traces::id_of);
         let guild = message.get("guild_id").as_ref().and_then(traces::id_of);
         !hidden_channel(channel, guild)
      })
      .map(Json::to_text)
      .collect::<Vec<_>>();
   (kept.len() != all.len()).then(|| format!("[{}]", kept.join(",")))
}

struct HiddenChats;

#[velacord_sdk::plugin(
   tags: Hook,
   platform: "desktop",
   grants: [rewrite, discord_write, navigation],
   description: "Hides chosen chats, servers and people: add them with a right-click, hide them all with a hotkey (lists, friends, search, mentions, counters and notifications) and bring them back with your PIN. Includes a panic key and, on Windows, a decoy screen.",
   warning: "Hidden chats aren't encrypted. The PIN only locks the screen, it does not protect your files, and turning this plugin off shows everything again. While hidden, it clears Discord's image cache and removes their IDs from Discord's log files and analytics. It saves a check value of your PIN and a code for each hidden chat on this PC",
   version: "1.0.4",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for HiddenChats {
   async fn init() -> Result<(), String> {
      LOCKED.set(true);
      let key = load_key().ok_or("no random key")?;
      STATE.with_borrow_mut(|state| {
         state.hidden.clear();
         state.stored = load_stored();
         state.key = Some(key);
      });
      define_settings();
      let rules = rules_for(SideList::Servers)
         .inspect_err(|err| write(Level::Warn, &format!("server list: {}", err.name())))
         .ok();
      let hooks = add_hooks();
      let interceptors = add_interceptors();
      let menus = add_menus();
      STATE.with_borrow_mut(|state| {
         state.rules = rules;
         state.hooks = hooks;
         state.interceptors = interceptors;
         state.menus = menus;
      });
      load_candidates().await;
      LOCKED.set(STATE.with_borrow(|state| state.stored.active));
      if !locked() && flag(CAPTURE_PROTECTION, false) {
         shield_on();
      }
      apply_state().await;
      if pc_check_on() {
         traces::forget_messages().await;
         traces::scrub().await;
      }
      LAST_ACTIVITY.set(now());
      bind_hotkeys();
      defer(Hook::Loop.into(), 0);
      Ok(())
   }

   async fn deferred(tag: Hook, _id: u64) {
      if tag == Hook::Loop {
         run_loop().await;
      }
   }

   async fn ui_event(tag: Hook, event: Event, _place: Place) {
      match (tag, event) {
         (Hook::Unlock, Event::Press) => toggle_protection().await,
         (Hook::Panic, Event::Press) => panic().await,
         (Hook::Cover, Event::Submit(pin)) => {
            if check_pin(&pin).await {
               STATE.with_borrow_mut(|state| state.cover = None);
            }
         },
         (hook, event) => dialog::event(hook, event).await,
      }
   }

   async fn setting_pressed(key: String) {
      match key.as_str() {
         ABOUT_PROTECTION => {
            if locked() {
               open_hidden_chats();
            } else {
               lock(Some("🔒 Protection on.".to_owned())).await;
            }
         },
         ABOUT_PIN => dialog::ask(Mode::Set, Done::PinSaved),
         _ => {},
      }
   }

   async fn setting_changed(key: String, _value: Value) {
      if matches!(key.as_str(), UNLOCK_HOTKEY | PANIC_HOTKEY) {
         define_settings();
         bind_hotkeys();
      }
   }

   fn menu_action_visible(tag: Hook, target: MenuTarget, id: u64) -> bool {
      let hidden = hidden_id(Some(id));
      let fits = match target {
         MenuTarget::User => Some(id) != current_user(),
         MenuTarget::Channel => STATE.with_borrow(|state| state.groups.contains(&id)),
         MenuTarget::Guild => true,
      };
      fits && match tag {
         Hook::AddPerson | Hook::AddGroup | Hook::AddServer => !hidden,
         Hook::RemovePerson | Hook::RemoveGroup | Hook::RemoveServer => hidden && !locked(),
         _ => false,
      }
   }

   async fn menu_action(tag: Hook, _child: Option<u32>, _target: MenuTarget, id: u64) {
      let hide = matches!(tag, Hook::AddPerson | Hook::AddGroup | Hook::AddServer);
      if has_pin() {
         change(id, hide).await;
      } else {
         dialog::ask(Mode::Set, Done::Change(id, hide));
      }
   }

   fn rewrite(tag: Hook, payload: &Payload) -> Verdict {
      match tag {
         Hook::Created => on_message(payload),
         Hook::Updated | Hook::Typing | Hook::Reaction | Hook::Reactions => on_carrier(payload),
         Hook::ChannelCreated => on_channel(payload),
         Hook::FriendAdded => on_friend(payload),
         Hook::GuildCreated => on_guild(payload),
         _ => Verdict::Keep,
      }
   }

   async fn gateway_event(tag: Hook, _payload: &Payload) {
      if tag != Hook::Ready {
         return;
      }
      sleep(3000).await;
      load_candidates().await;
      if locked() {
         STATE.with_borrow_mut(|state| state.removed_channels.clear());
         apply_state().await;
         if flag(PC_CHECK_MODE, true) {
            traces::forget_messages().await;
         }
      }
   }

   async fn account_switched(_user: u64) {
      load_candidates().await;
      apply_state().await;
   }

   fn discord_request(tag: Hook, _request: Request, body: &Body) -> RequestVerdict {
      if tag != Hook::Science {
         return RequestVerdict::Keep;
      }
      filtered_science(body).map_or(RequestVerdict::Keep, RequestVerdict::Replace)
   }

   async fn discord_rewrite_response(tag: Hook, request: Request, status: u16, body: &Body) -> Option<Response> {
      if !locked() || !(200..300).contains(&status) {
         return None;
      }
      match tag {
         Hook::MessagesGet => {
            let channel = request.channel;
            let guild = request.guild;
            (hidden_channel(channel, guild) && (private_hidden(channel) || flag(PC_CHECK_MODE, true))).then(|| {
               Response {
                  status,
                  body: "[]".to_owned(),
               }
            })
         },
         Hook::MentionsGet => filtered_mentions(body).map(|body| Response { status, body }),
         _ => None,
      }
   }
}
