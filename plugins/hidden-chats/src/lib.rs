mod crypto;
mod dialog;
mod traces;

use std::{
   any::Any,
   collections::{
      BTreeMap,
      BTreeSet,
   },
};

use velacord_sdk::{
   Hold,
   Spot,
   ToJson,
   Tree,
   Trouble,
   Verdict,
   app,
   coding,
   data,
   data::mark,
   desktop,
   desktop::{
      Cover,
      CoverFace,
      Shade,
      Waiting,
   },
   events,
   events::{
      Heard,
      Only,
   },
   lists,
   lists::{
      RuleSet,
      Which,
   },
   menus,
   menus::{
      On,
      Row,
   },
   options,
   options::{
      Control,
      OptionRow,
      Value,
   },
   rest,
   rest::{
      Endpoint,
      Method,
      Request,
      Route,
      Target,
   },
   screen,
   screen::Keys,
   stay,
   store,
   travel,
   view::Touch,
};

use crate::{
   crypto::{
      pin_hash,
      same,
      tag_of,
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

const KEY_OF_STATE: &str = "state";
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
   shield:           Option<Shade>,
   cover:            Option<Cover>,
}

velacord_sdk::memory! {
   UNLOCK_KEYS: Option<Box<dyn Any>>;
   PANIC_KEYS: Option<Box<dyn Any>>;
   STATE: State;
   LOCKED: Cell<bool> = true;
   LAST_ACTIVITY: Cell<u64>;
   WAS_MINIMIZED: Cell<bool>;
}

fn locked() -> bool {
   LOCKED.get()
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
      setting_with_text(UNLOCK_HOTKEY, DEFAULT_UNLOCK),
      setting_with_text(PANIC_HOTKEY, DEFAULT_PANIC),
   );
   let mut specs = vec![OptionRow::button([
      ABOUT_PROTECTION,
      if locked() {
         "Turn protection off"
      } else {
         "Turn protection on"
      },
      &format!("{status}\n{muted}"),
   ])];
   if !has_pin || !locked() {
      specs.push(OptionRow::button([
         ABOUT_PIN,
         if has_pin { "Change PIN" } else { "Set PIN" },
         "",
      ]));
   }
   specs
}

fn set_up_settings() {
   let mut specs = about_specs();
   specs.extend([
      OptionRow::line([UNLOCK_HOTKEY, "Protection hotkey", "Press once to turn protection on (instantly, no PIN). Press again to enter your PIN and turn it off. On Windows it also works while Discord is in the background. Format like Control+Alt+G."], DEFAULT_UNLOCK),
      OptionRow::line([PANIC_HOTKEY, "Panic hotkey", "Turns protection on, leaves any protected chat and shows the decoy (the decoy needs Windows)."], DEFAULT_PANIC),
      OptionRow::switch([AUTO_PROTECT_PROGRAMS, "Protect when programs run", "Turn protection on as soon as one of the programs below is running. Off by default (hotkey only)."], false),
      OptionRow::line([WATCH_PROGRAMS, "Programs to watch", "Programs for the option above, separated by commas."], &DEFAULT_WATCHED.join(", ")),
      OptionRow::of([AUTO_LOCK_MINUTES, "Auto lock after minutes", "Turn protection on after this many minutes without mouse or keyboard input in Discord (0 = never, the default)."], Control::Number(0.0)),
      OptionRow::switch([LOCK_WHEN_HIDDEN, "Lock when minimized", "Windows only. Turn protection on as soon as Discord is minimized. Off by default."], false),
      OptionRow::switch([CAPTURE_PROTECTION, "Capture protection", "Windows only. While protection is off, Discord shows up black in screenshots, recordings, screen shares and remote desktop tools. Off by default."], false),
      OptionRow::one_of([DECOY, "Decoy", "Windows only. What the panic hotkey shows. On other systems it only turns protection on. To close it, type your PIN (nothing is shown) and press Enter."], "loading", &[["loading", "Fake loading screen (\"Discord is updating…\")"], ["text", "Harmless text"], ["none", "None, just turn protection on"]]),
      OptionRow::line([DECOY_TEXT, "Decoy text", "Text for the \"Harmless text\" decoy."], DEFAULT_DECOY_TEXT),
      OptionRow::line([SAFE_PATH, "Safe place", "Where Discord switches to if a protected chat is open when protection turns on."], DEFAULT_SAFE_PATH),
      OptionRow::switch([PC_CHECK_MODE, "PC check mode", "For PC checks where Discord has to stay open: while protection is on, messages, mentions and typing of protected chats are kept out of Discord's lists, the image cache is cleared and their IDs are removed from Discord's log files. This lowers what is left on this PC, but it can't promise that nothing is left. New messages there are not lost, they load when you open the chat after turning protection off."], true),
      OptionRow::switch([CLEAR_CACHE_ON_LOCK, "Clear image cache on lock", "Clear Discord's image cache when protection turns on (images load once more afterwards)."], false),
   ]);
   options::show(&specs);
}

fn flag(key: &str, default: bool) -> bool {
   match options::read(key) {
      Value::Switch(on) => on,
      _ => default,
   }
}

fn setting_with_text(key: &str, default: &str) -> String {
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

fn optional_text(text: Option<&String>) -> String {
   text.map_or_else(|| "null".to_owned(), |text| text.to_json())
}

fn save() {
   let stored = STATE.with_borrow(|state| state.stored.clone());
   let tags = stored
      .tags
      .iter()
      .map(|tag| tag.to_json())
      .collect::<Vec<_>>()
      .join(",");
   let json = format!(
      "{{\"salt\":{},\"pinHash\":{},\"tags\":[{tags}],\"active\":{}}}",
      optional_text(stored.salt.as_ref()),
      optional_text(stored.pin_hash.as_ref()),
      stored.active,
   );
   if let Err(err) = store::write(KEY_OF_STATE, &json) {
      app::warn(&format!("saving: {}", err.name()));
      screen::toast("Hidden Chats couldn't save your changes");
   }
   set_up_settings();
}

fn load_stored() -> Stored {
   let Some(json) = store::load::<Tree>(KEY_OF_STATE) else {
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
      .and_then(|text| coding::from_base64(&text))
      .filter(|key| key.len() == 32)
   {
      return Some(key);
   }
   let key = desktop::random(32);
   if key.len() != 32 {
      return None;
   }
   store::write(KEY_KEY, &(coding::base64(&key)).to_json()).ok()?;
   Some(key)
}

fn has_pin() -> bool {
   STATE.with_borrow(|state| state.stored.pin_hash.is_some())
}

pub async fn set_pin(pin: &str) {
   let salt = desktop::random(16);
   let hash = pin_hash(pin, &salt).await;
   STATE.with_borrow_mut(|state| {
      state.stored.salt = Some(coding::base64(&salt));
      state.stored.pin_hash = Some(hash);
   });
   save();
}

pub async fn check_pin(pin: &str) -> bool {
   let Some((salt, stored)) = STATE.with_borrow(|state| {
      Some((
         coding::from_base64(state.stored.salt.as_ref()?)?,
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
   set_up_settings();
}

fn safe_link() -> String {
   let path = setting_with_text(SAFE_PATH, DEFAULT_SAFE_PATH);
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
   setting_with_text(DECOY, "loading")
}

fn show_decoy() {
   let choice = decoy_choice();
   if STATE.with_borrow(|state| state.cover.is_some()) || choice == "none" || !has_pin() {
      return;
   }
   let look = if choice == "text" {
      CoverFace::Text(setting_with_text(DECOY_TEXT, DEFAULT_DECOY_TEXT))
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

fn add_hotkey(tag: Hook, keys: &Keys) -> Result<Box<dyn Any>, Trouble> {
   match desktop::add_hotkey(tag, keys) {
      Ok(hotkey) => Ok(Box::new(hotkey)),
      Err(Trouble::OtherSystem) => Ok(Box::new(screen::shortcut(tag, keys)?)),
      Err(why) => Err(why),
   }
}

fn bind_hotkeys() {
   let failed = [
      (&UNLOCK_KEYS, Hook::Unlock, UNLOCK_HOTKEY, DEFAULT_UNLOCK),
      (&PANIC_KEYS, Hook::Panic, PANIC_HOTKEY, DEFAULT_PANIC),
   ]
   .into_iter()
   .filter_map(|(place, hook, key, default)| {
      let typed = setting_with_text(key, default);
      screen::bind(place, &typed, |_| true, |keys| add_hotkey(hook, keys))
         .failed()
         .then(|| typed.trim().to_owned())
   })
   .collect::<Vec<_>>();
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
   let names = setting_with_text(WATCH_PROGRAMS, &DEFAULT_WATCHED.join(", "))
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
         setting_with_text(UNLOCK_HOTKEY, DEFAULT_UNLOCK)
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

fn row_for_menu(label: &str, icon: &str) -> Row {
   Row::new(label, icon).asking()
}

const HIDE: (&str, &str) = ("Hide with Hidden Chats", "Lock");
const SHOW: (&str, &str) = ("Stop hiding (Hidden Chats)", "LockUnlocked");

fn add_menus() {
   for (hook, target, (label, icon)) in [
      (Hook::AddPerson, On::Person, HIDE),
      (Hook::RemovePerson, On::Person, SHOW),
      (Hook::AddGroup, On::Channel, HIDE),
      (Hook::RemoveGroup, On::Channel, SHOW),
      (Hook::AddServer, On::Guild, HIDE),
      (Hook::RemoveServer, On::Guild, SHOW),
   ] {
      menus::add(hook, target, &row_for_menu(label, icon)).offer("the menu stays without its row");
   }
}

fn add_hooks() {
   let all = Only::ALL;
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
      events::listen_first(hook, event, all).offer(&format!("no {event}"));
   }
   events::listen(Hook::Ready, events::Event::Ready, all).offer("no READY");
}

fn add_interceptors() {
   stay([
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
   ]);
}

fn spot_of_message(payload: &Heard, json: &Tree) -> (Option<u64>, Option<u64>) {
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
   let author = json.author();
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
   let (channel, guild) = spot_of_message(payload, &json);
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
   let (channel, guild) = spot_of_message(payload, &json);
   if hidden_channel(channel, guild) && (private_hidden(channel) || flag(PC_CHECK_MODE, true)) {
      false
   } else {
      true
   }
}

fn handle_channel(payload: &Heard) -> bool {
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
            .filter_map(Tree::as_id)
            .collect::<Vec<_>>()
      })
      .filter(|ids| !ids.is_empty())
      .or_else(|| {
         json.at("recipients").map(|users| {
            users
               .items()
               .iter()
               .filter_map(|user| user.id("id"))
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
   let Some(user) = payload.id("id").or_else(|| json.id("user_id")) else {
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
         let channel = message.channel();
         let guild = message.guild();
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
      set_up_settings();
      let rules = lists::rules(Which::Servers)
         .inspect_err(|err| app::warn(&format!("server list: {}", err.name())))
         .ok();
      add_hooks();
      add_interceptors();
      add_menus();
      STATE.with_borrow_mut(|state| {
         state.rules = rules;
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
         set_up_settings();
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
         Hook::ChannelCreated => handle_channel(payload),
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
