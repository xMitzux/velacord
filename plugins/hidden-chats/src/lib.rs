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

use velacord_sdk::{
   Icon,
   Spot,
   Tree,
   Trouble,
   Verdict,
   app,
   data::{
      self,
      mark,
   },
   desktop::{
      self,
      Cover,
      CoverFace,
      Shade,
      Waiting,
   },
   events::{
      self,
      Heard,
      Listener,
      Only,
   },
   lists::{
      self,
      RuleSet,
      Which,
   },
   menus::{
      self,
      Entry,
      On,
      Row,
   },
   options::{
      self,
      Choice,
      Control,
      OptionRow,
      Switch,
      Value,
   },
   rest::{
      self,
      Endpoint,
      Method,
      Request,
      Route,
      Target,
   },
   screen::{
      self,
      Keys,
   },
   store,
   travel,
   view::Touch,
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
   rules:            Option<RuleSet>,
   hooks:            Vec<Listener>,
   interceptors:     Vec<rest::Watch>,
   menus:            Vec<Entry>,
   shortcuts:        Vec<Box<dyn Any>>,
   shield:           Option<Shade>,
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

fn text(key: &str, title: &str, description: &str, default: &str) -> OptionRow {
   OptionRow {
      key:     key.to_owned(),
      title:   title.to_owned(),
      about:   Some(description.to_owned()),
      control: Control::Line(default.to_owned()),
   }
}

fn option(value: &str, label: &str) -> options::Offer {
   options::Offer {
      value: value.to_owned(),
      label: label.to_owned(),
   }
}

fn about_specs() -> Vec<OptionRow> {
   let has_pin = has_pin();
   let count = STATE.with_borrow(|state| state.hidden.len());
   let status = if !has_pin {
      "No PIN set yet.".to_owned()
   } else if locked() {
      "🔒 Protection is ON. Protected chats are hidden.".to_owned()
   } else {
      format!(
         "🔓 Protection is OFF · {count} chats, servers or people protected (visible until you turn it on)."
      )
   };
   let muted = format!(
      "Right-click a chat, group, server or person → \"Hide with Hidden Chats\". {} turns protection on (instantly) and off (with your PIN). Panic: {}. Nothing turns on by itself unless you enable it below. Only affects Discord on this PC; your phone and the people you chat with notice nothing.",
      text_setting(UNLOCK_HOTKEY, DEFAULT_UNLOCK),
      text_setting(PANIC_HOTKEY, DEFAULT_PANIC),
   );
   let mut specs = vec![OptionRow {
      key:     ABOUT_PROTECTION.to_owned(),
      title:   if locked() {
         "Turn protection off"
      } else {
         "Turn protection on"
      }
      .to_owned(),
      about:   Some(format!("{status}\n{muted}")),
      control: Control::Button(None),
   }];
   if !has_pin || !locked() {
      specs.push(OptionRow {
         key:     ABOUT_PIN.to_owned(),
         title:   if has_pin { "Change PIN" } else { "Set PIN" }.to_owned(),
         about:   None,
         control: Control::Button(None),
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
      OptionRow {
         key:         AUTO_LOCK_MINUTES.to_owned(),
         title:       "Auto lock after minutes".to_owned(),
         about: Some(
            "Turn protection on after this many minutes without mouse or keyboard input in Discord (0 = never, the default)."
               .to_owned(),
         ),
         control:        Control::Number(0.0),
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
      OptionRow {
         key:         DECOY.to_owned(),
         title:       "Decoy".to_owned(),
         about: Some(
            "Windows only. What the panic hotkey shows. On other systems it only turns protection on. To close it, type your PIN (nothing is shown) and press Enter."
               .to_owned(),
         ),
         control:        Control::Choice(Choice {
            offers: vec![
               option("loading", "Fake loading screen (\"Discord is updating…\")"),
               option("text", "Harmless text"),
               option("none", "None, just turn protection on"),
            ],
            usual: "loading".to_owned(),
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
   options::show(&specs);
}

fn flag(key: &str, default: bool) -> bool {
   match options::read(key) {
      Value::Switch(on) => on,
      _ => default,
   }
}

fn text_setting(key: &str, default: &str) -> String {
   match options::read(key) {
      Value::Text(text) => text,
      _ => default.to_owned(),
   }
}

fn number_setting(key: &str) -> f64 {
   match options::read(key) {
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
   if let Err(err) = store::write(STATE_KEY, &json) {
      app::warn(&format!("saving: {}", err.name()));
      screen::toast("Hidden Chats couldn't save your changes");
   }
   define_settings();
}

fn load_stored() -> Stored {
   let Some(json) = store::load::<Tree>(STATE_KEY) else {
      return Stored::default();
   };
   Stored {
      salt:     json.text("salt"),
      pin_hash: json.text("pinHash"),
      tags:     json
         .at("tags")
         .map(|tags| tags.items().iter().filter_map(Tree::as_text).collect())
         .unwrap_or_default(),
      active:   json.truth("active").unwrap_or(false),
   }
}

fn load_key() -> Option<Vec<u8>> {
   if let Some(key) = store::load::<Tree>(KEY_KEY)
      .and_then(|value| value.as_text())
      .and_then(|text| from_b64(&text))
      .filter(|key| key.len() == 32)
   {
      return Some(key);
   }
   let key = desktop::random(32);
   if key.len() != 32 {
      return None;
   }
   store::write(KEY_KEY, &json_text(&to_b64(&key))).ok()?;
   Some(key)
}

fn has_pin() -> bool {
   STATE.with_borrow(|state| state.stored.pin_hash.is_some())
}

pub async fn set_pin(pin: &str) {
   let salt = desktop::random(16);
   let hash = pin_hash(pin, &salt).await;
   STATE.with_borrow_mut(|state| {
      state.stored.salt = Some(to_b64(&salt));
      state.stored.pin_hash = Some(hash);
   });
   save();
}

pub async fn check_pin(pin: &str) -> bool {
   let Some((salt, stored)) = STATE.with_borrow(|state| {
      Some((
         from_b64(state.stored.salt.as_ref()?)?,
         state.stored.pin_hash.clone()?,
      ))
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
      || channel.is_some_and(|channel| {
         STATE.with_borrow(|state| state.server_channels.contains_key(&channel))
      })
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
         app::warn(&format!("hiding servers: {}", err.name()));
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
   let path = if path.is_empty() {
      DEFAULT_SAFE_PATH
   } else {
      path
   };
   if path.starts_with("http") || path.starts_with("discord:") {
      path.to_owned()
   } else {
      format!("https://discord.com/{}", path.trim_start_matches('/'))
   }
}

fn leave_hidden() {
   let place = screen::here();
   if hidden_channel(place.channel, place.guild)
      && let Err(err) = travel::to_link(&safe_link())
   {
      app::note(&format!("leaving a protected chat: {}", err.name()));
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
      screen::toast(&notice);
   }
   apply_state().await;
   if flag(CLEAR_CACHE_ON_LOCK, false) || flag(PC_CHECK_MODE, true) {
      if let Err(err) = desktop::clear_pictures().await {
         app::note(&format!("image cache: {}", err.name()));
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
   LAST_ACTIVITY.set(app::clock());
   if flag(CAPTURE_PROTECTION, false) {
      shield_on();
   }
   apply_state().await;
}

fn shield_on() {
   match desktop::keep_off_captures() {
      Ok(shield) => STATE.with_borrow_mut(|state| state.shield = Some(shield)),
      Err(err) => app::warn(&format!("capture protection: {}", err.name())),
   }
}

async fn unlocked() {
   unlock().await;
   screen::toast("🔓 Protection off. Everything is visible again.");
}

fn open_hidden_chats() {
   if !locked() {
      return;
   }
   if !has_pin() {
      dialog::ask(Mode::Set, Done::Unlocked);
      return;
   }
   desktop::to_front();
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
      CoverFace::Text(text_setting(DECOY_TEXT, DEFAULT_DECOY_TEXT))
   } else {
      CoverFace::Waiting(Waiting {
         title:  "Discord is updating…".to_owned(),
         detail: "This may take a moment.".to_owned(),
      })
   };
   match desktop::show_cover(Hook::Cover, &look) {
      Ok(cover) => STATE.with_borrow_mut(|state| state.cover = Some(cover)),
      Err(err) => app::warn(&format!("decoy: {}", err.name())),
   }
}

async fn panic() {
   lock(None).await;
   leave_hidden();
   if decoy_choice() != "none" && !has_pin() {
      screen::toast("Decoy skipped. Set a PIN first.");
      return;
   }
   show_decoy();
}

fn parse_hotkey(text: &str) -> Option<Keys> {
   let mut shortcut = Keys {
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

fn add_hotkey(tag: u32, shortcut: &Keys) -> Result<Box<dyn Any>, String> {
   match desktop::add_hotkey(tag, shortcut) {
      Ok(hotkey) => Ok(Box::new(hotkey)),
      Err(Trouble::OtherSystem) => {
         screen::shortcut(tag, shortcut)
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
            app::note(&format!("hotkey {accelerator}: {err}"));
            failed.push(accelerator);
         },
         None => failed.push(accelerator),
      }
   }
   STATE.with_borrow_mut(|state| state.shortcuts = held);
   if !failed.is_empty() {
      screen::toast(&format!(
         "Hidden Chats: the hotkey {} is not available",
         failed.join(", ")
      ));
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
   if let Some(found) = desktop::running(&names).first() {
      lock(Some(format!("🔒 Protection on: {found} is running"))).await;
   }
}

fn note_activity() {
   if desktop::in_front() == Some(true)
      && let Some(idle) = desktop::idle_ms()
   {
      let at = app::clock().saturating_sub(u64::from(idle));
      if at > LAST_ACTIVITY.get() {
         LAST_ACTIVITY.set(at);
      }
   }
}

async fn run_loop() {
   let mut ticks: u64 = 0;
   loop {
      app::sleep(TICK_MS).await;
      ticks += 1;
      let minimized = desktop::minimized() == Some(true);
      let became_hidden = minimized && !WAS_MINIMIZED.get();
      WAS_MINIMIZED.set(minimized);
      if became_hidden && flag(LOCK_WHEN_HIDDEN, false) {
         lock(None).await;
      }
      note_activity();
      if ticks.is_multiple_of(15) {
         let minutes = number_setting(AUTO_LOCK_MINUTES);
         #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "minutes are a small setting"
         )]
         let limit = (minutes * 60_000.0) as u64;
         if !locked() && minutes > 0.0 && app::clock().saturating_sub(LAST_ACTIVITY.get()) > limit {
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
      screen::toast("Hidden Chats couldn't start.");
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
   screen::toast(&if !hide {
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
      Done::PinSaved => screen::toast("PIN saved."),
      Done::Change(id, hide) => change(id, hide).await,
   }
}

fn menu_row(label: &str, icon: &str) -> Row {
   Row {
      face:       menus::Choice {
         label:  label.to_owned(),
         icon:   Some(Icon::Named(icon.to_owned())),
         danger: false,
      },
      order:      0,
      asks_first: true,
      children:   Vec::new(),
   }
}

const HIDE: (&str, &str) = ("Hide with Hidden Chats", "Lock");
const SHOW: (&str, &str) = ("Stop hiding (Hidden Chats)", "LockUnlocked");

fn add_menus() -> Vec<Entry> {
   [
      (Hook::AddPerson, On::Person, HIDE),
      (Hook::RemovePerson, On::Person, SHOW),
      (Hook::AddGroup, On::Channel, HIDE),
      (Hook::RemoveGroup, On::Channel, SHOW),
      (Hook::AddServer, On::Guild, HIDE),
      (Hook::RemoveServer, On::Guild, SHOW),
   ]
   .into_iter()
   .filter_map(|(hook, target, (label, icon))| {
      menus::add(hook, target, &menu_row(label, icon))
         .inspect_err(|err| app::note(&format!("no menu row: {}", err.name())))
         .ok()
   })
   .collect()
}

fn add_hooks() -> Vec<Listener> {
   let all = Only::ALL;
   let mut hooks = Vec::new();
   for (hook, event) in [
      (Hook::Created, events::Event::MessageCreate.name()),
      (Hook::Updated, events::Event::MessageUpdate.name()),
      (Hook::Typing, events::Event::TypingStart.name()),
      (Hook::Reaction, "MESSAGE_REACTION_ADD"),
      (Hook::Reactions, "MESSAGE_REACTION_ADD_MANY"),
      (Hook::ChannelCreated, events::Event::ChannelCreate.name()),
      (Hook::FriendAdded, events::Event::RelationshipAdd.name()),
      (Hook::GuildCreated, events::Event::GuildCreate.name()),
   ] {
      match events::listen_first(hook, event, all) {
         Ok(subscription) => hooks.push(subscription),
         Err(err) => app::note(&format!("no {event}: {err:?}")),
      }
   }
   match events::listen(Hook::Ready, events::Event::Ready, all) {
      Ok(subscription) => hooks.push(subscription),
      Err(err) => app::note(&format!("no READY: {err:?}")),
   }
   hooks
}

fn add_interceptors() -> Vec<rest::Watch> {
   vec![
      rest::hold_answers(
         Hook::MessagesGet,
         &Route::to(Endpoint::Messages).only(Method::Get),
      ),
      rest::hold_answers(
         Hook::MentionsGet,
         &Route::to(Target::Path("/users/@me/mentions".to_owned())).only(Method::Get),
      ),
      rest::hold_requests(
         Hook::Science,
         &Route::to(Target::Path("/science".to_owned())).only(Method::Post),
      ),
   ]
}

fn message_place(payload: &Heard, json: &Tree) -> (Option<u64>, Option<u64>) {
   let channel = payload.channel().or_else(|| json.id("message/channel_id"));
   (channel, payload.guild())
}

fn new_dm_from_hidden(json: &Tree, channel: Option<u64>) -> bool {
   let Some(channel) = channel else {
      return false;
   };
   if json
      .at("guild_id")
      .is_some_and(|guild| guild.sort() != data::Kind::Nothing)
   {
      return false;
   }
   let author = json.id("author/id");
   if !hidden_id(author) || author == app::me() {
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

fn on_message(payload: &Heard) -> bool {
   let json = payload;
   let (channel, guild) = message_place(payload, &json);
   let hidden = hidden_channel(channel, guild) || new_dm_from_hidden(&json, channel);
   if !hidden {
      return true;
   }
   if let Some(message) = payload.message() {
      if let Err(err) = message.set_marks(message.marks() | mark::SILENT) {
         app::warn(&format!("silencing a protected chat: {err:?}"));
      }
   }
   if locked() && (private_hidden(channel) || flag(PC_CHECK_MODE, true)) {
      false
   } else {
      true
   }
}

fn on_carrier(payload: &Heard) -> bool {
   if !locked() {
      return true;
   }
   let json = payload;
   let (channel, guild) = message_place(payload, &json);
   if hidden_channel(channel, guild) && (private_hidden(channel) || flag(PC_CHECK_MODE, true)) {
      false
   } else {
      true
   }
}

fn on_channel(payload: &Heard) -> bool {
   let json = payload;
   let Some(id) = payload.id("id") else {
      return true;
   };
   let kind = json.id("type");
   if !matches!(kind, Some(1 | 3)) {
      return true;
   }
   let people = json
      .at("recipient_ids")
      .map(|ids| {
         ids.items()
            .iter()
            .filter_map(traces::id_of)
            .collect::<Vec<_>>()
      })
      .filter(|ids| !ids.is_empty())
      .or_else(|| {
         json.at("recipients").map(|users| {
            users
               .items()
               .iter()
               .filter_map(|user| user.at("id").as_ref().and_then(traces::id_of))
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
      STATE.with_borrow_mut(|state| state.removed_channels.insert(id, json.json(false)));
      return false;
   }
   true
}

fn on_friend(payload: &Heard) -> bool {
   let json = payload;
   let Some(user) = payload
      .id("id")
      .or_else(|| json.at("user_id").as_ref().and_then(traces::id_of))
   else {
      return true;
   };
   if json.id("type") == Some(traces::FRIEND) {
      STATE.with_borrow_mut(|state| state.friends.insert(user));
   }
   match_ids(&[user]);
   if locked() && hidden_id(Some(user)) {
      STATE.with_borrow_mut(|state| state.removed_friends.insert(user, json.json(false)));
      return false;
   }
   true
}

fn on_guild(payload: &Heard) -> bool {
   if let Some(id) = payload.id("id")
      && match_ids(&[id])
   {
      apply_servers();
   }
   true
}

fn filtered_science(body: &Tree) -> Option<String> {
   let ids = STATE.with_borrow(|state| state.hidden.iter().map(u64::to_string).collect::<Vec<_>>());
   if ids.is_empty() {
      return None;
   }
   let json = body.copy()?;
   let events = json.at("events")?;
   if events.sort() != data::Kind::List {
      return None;
   }
   let all = events.items();
   let kept = all
      .iter()
      .map(|it| it.json(false))
      .filter(|event| !ids.iter().any(|id| event.contains(id.as_str())))
      .collect::<Vec<_>>();
   if kept.len() == all.len() {
      return None;
   }
   json
      .change("events", &format!("[{}]", kept.join(",")))
      .then(|| json.json(false))
}

fn filtered_mentions(body: &Tree) -> Option<String> {
   if body.sort() != data::Kind::List {
      return None;
   }
   let all = body.items();
   let kept = all
      .iter()
      .filter(|message| {
         let channel = message.at("channel_id").as_ref().and_then(traces::id_of);
         let guild = message.at("guild_id").as_ref().and_then(traces::id_of);
         !hidden_channel(channel, guild)
      })
      .map(|it| it.json(false))
      .collect::<Vec<_>>();
   (kept.len() != all.len()).then(|| format!("[{}]", kept.join(",")))
}

struct HiddenChats;

#[velacord_sdk::plugin(
   tags: Hook,
   platform: "desktop",
   description: "Hides chosen chats, servers and people: add them with a right-click, hide them all with a hotkey (lists, friends, search, mentions, counters and notifications) and bring them back with your PIN. Includes a panic key and, on Windows, a decoy screen.",
   warning: "Hidden chats aren't encrypted. The PIN only locks the screen, it does not protect your files, and turning this plugin off shows everything again. While hidden, it clears Discord's image cache and removes their IDs from Discord's log files and analytics. It saves a check value of your PIN and a code for each hidden chat on this PC",
   version: "1.0.5",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for HiddenChats {
   async fn start() -> Result<(), String> {
      LOCKED.set(true);
      let key = load_key().ok_or("no random key")?;
      STATE.with_borrow_mut(|state| {
         state.hidden.clear();
         state.stored = load_stored();
         state.key = Some(key);
      });
      define_settings();
      let rules = lists::rules(Which::Servers)
         .inspect_err(|err| app::warn(&format!("server list: {}", err.name())))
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
      LAST_ACTIVITY.set(app::clock());
      bind_hotkeys();
      app::later(Hook::Loop, 0);
      Ok(())
   }

   async fn later(tag: Hook, _id: u64) {
      if tag == Hook::Loop {
         run_loop().await;
      }
   }

   async fn touched(tag: Hook, event: Touch, _place: Spot) {
      match (tag, event) {
         (Hook::Unlock, Touch::Pressed) => toggle_protection().await,
         (Hook::Panic, Touch::Pressed) => panic().await,
         (Hook::Cover, Touch::Entered(pin)) => {
            if check_pin(&pin).await {
               STATE.with_borrow_mut(|state| state.cover = None);
            }
         },
         (hook, event) => dialog::event(hook, event).await,
      }
   }

   async fn pressed(key: String) {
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

   async fn changed(key: String, _value: Value) {
      if matches!(key.as_str(), UNLOCK_HOTKEY | PANIC_HOTKEY) {
         define_settings();
         bind_hotkeys();
      }
   }

   fn row_fits(tag: Hook, target: On, id: u64) -> bool {
      let hidden = hidden_id(Some(id));
      let fits = match target {
         On::Person => Some(id) != app::me(),
         On::Channel => STATE.with_borrow(|state| state.groups.contains(&id)),
         On::Guild => true,
      };
      fits
         && match tag {
            Hook::AddPerson | Hook::AddGroup | Hook::AddServer => !hidden,
            Hook::RemovePerson | Hook::RemoveGroup | Hook::RemoveServer => hidden && !locked(),
            _ => false,
         }
   }

   async fn row_chosen(tag: Hook, _child: Option<u32>, _target: On, id: u64) {
      let hide = matches!(tag, Hook::AddPerson | Hook::AddGroup | Hook::AddServer);
      if has_pin() {
         change(id, hide).await;
      } else {
         dialog::ask(Mode::Set, Done::Change(id, hide));
      }
   }

   fn passes(tag: Hook, payload: &Heard) -> bool {
      match tag {
         Hook::Created => on_message(payload),
         Hook::Updated | Hook::Typing | Hook::Reaction | Hook::Reactions => on_carrier(payload),
         Hook::ChannelCreated => on_channel(payload),
         Hook::FriendAdded => on_friend(payload),
         Hook::GuildCreated => on_guild(payload),
         _ => true,
      }
   }

   async fn heard(tag: Hook, _payload: &Heard) {
      if tag != Hook::Ready {
         return;
      }
      app::sleep(3000).await;
      load_candidates().await;
      if locked() {
         STATE.with_borrow_mut(|state| state.removed_channels.clear());
         apply_state().await;
         if flag(PC_CHECK_MODE, true) {
            traces::forget_messages().await;
         }
      }
   }

   async fn account(_user: u64) {
      load_candidates().await;
      apply_state().await;
   }

   fn asked(tag: Hook, _request: Request, body: &Tree) -> Verdict {
      if tag != Hook::Science {
         return Verdict::Keep;
      }
      filtered_science(body).map_or(Verdict::Keep, Verdict::Swap)
   }

   async fn held(tag: Hook, request: Request, status: u16, body: &Tree) -> Option<(u16, String)> {
      if !locked() || !(200..300).contains(&status) {
         return None;
      }
      match tag {
         Hook::MessagesGet => {
            let channel = request.channel;
            let guild = request.guild;
            (hidden_channel(channel, guild)
               && (private_hidden(channel) || flag(PC_CHECK_MODE, true)))
            .then(|| (status, "[]".to_owned()))
         },
         Hook::MentionsGet => filtered_mentions(body).map(|body| (status, body)),
         _ => None,
      }
   }
}
