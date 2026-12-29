use velacord_sdk::{
   ToJson as _,
   build,
};
mod clock;
mod kit;

use std::{
   cell::{
      Cell as Flag,
      RefCell,
   },
   collections::{
      HashMap,
      HashSet,
   },
};

use velacord_sdk::{
   Icon,
   Spot,
   Tree,
   app::{
      self,
      Level,
   },
   data,
   events::{
      self,
      Heard,
      Listener,
      Only,
   },
   options::{
      self,
      Control,
      OptionRow,
      Switch,
   },
   past::{
      self,
      Cell,
   },
   screen::{
      self,
      Dialog,
      DialogSize,
      Shown,
      Slot,
   },
   store,
   view::{
      Align,
      ButtonLook,
      Gap,
      Lettering,
      Node,
      Offer,
      Part,
      Pick,
      Picture,
      Stack,
      Touch,
   },
};

const GREEN: u32 = 0x23A55A;
const SESSIONS_KEY: &str = "sessions";
const SESSION_LIMIT: usize = 40;
const MOMENT_LIMIT: usize = 300;
const SAVE_DELAY_MS: u32 = 3000;
const ACTIVITY_SHOWN: usize = 120;

const HOOK_VOICE: u32 = 1;
const HOOK_CALL: u32 = 2;
const HOOK_GUILD: u32 = 3;
const HOOK_SUPPLEMENTAL: u32 = 4;
const HOOK_PASSIVE: u32 = 5;
const HOOK_CALL_DELETE: u32 = 6;
const HOOK_SAVE: u32 = 10;
const HOOK_TITLE: u32 = 11;
const HOOK_NAMES: u32 = 12;
const CHAT_BUTTON: u32 = 20;
const CALL_BUTTON: u32 = 21;
const PAGE_ROOT: u32 = 30;
const TABS: u32 = 31;
const BACK: u32 = 32;
const DELETE_SHOWN: u32 = 33;
const OPEN_ROWS: u32 = 1000;

const TIMELINE_ICON: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none"><path d="M3 12h4l3-9 4 18 3-9h4" stroke="#000" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/></svg>"##;

const JOIN: u8 = 0;
const LEAVE: u8 = 1;
const MUTE: u8 = 2;
const UNMUTE: u8 = 3;
const DEAFEN: u8 = 4;
const UNDEAFEN: u8 = 5;
const STREAM: u8 = 6;
const STREAM_END: u8 = 7;
const CAMERA: u8 = 8;
const CAMERA_OFF: u8 = 9;

#[derive(Clone, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Moment {
   #[json(name = "u")]
   user: u64,
   #[json(name = "k")]
   kind: u8,
   #[json(name = "t")]
   at:   u64,
}

#[derive(Clone, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Session {
   channel: u64,
   guild:   Option<u64>,
   title:   String,
   server:  Option<String>,
   start:   u64,
   end:     Option<u64>,
   moments: Vec<Moment>,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
struct VoiceState {
   channel: u64,
   guild:   Option<u64>,
   mute:    bool,
   deaf:    bool,
   stream:  bool,
   video:   bool,
}

#[derive(Clone)]
struct Options {
   mutes:       bool,
   streams:     bool,
   cameras:     bool,
   side_handle: bool,
   date_style:  String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum View {
   Live,
   History,
   Detail(u64),
   Side,
}

#[derive(Default)]
struct Totals {
   in_call:   u64,
   muted:     u64,
   deafened:  u64,
   streaming: u64,
   camera:    u64,
}

struct Page {
   _mounted: Shown,
   root:     Node,
   tabs:     Option<Node>,
   tabs_on:  bool,
   body:     Node,
   content:  Option<Node>,
   view:     View,
   rows:     Vec<u64>,
}

struct HeaderButton {
   _node:    Node,
   _mounted: Shown,
}

thread_local! {
   static OPTIONS: RefCell<Option<Options>> = const { RefCell::new(None) };
   static STATES: RefCell<HashMap<u64, VoiceState>> = RefCell::default();
   static CURRENT: RefCell<Option<Session>> = const { RefCell::new(None) };
   static PAST: RefCell<Option<Vec<Session>>> = const { RefCell::new(None) };
   static NAMES: RefCell<HashMap<u64, (String, Option<String>)>> = RefCell::default();
   static SAVING: Flag<bool> = const { Flag::new(false) };
   static PAGE: RefCell<Option<Page>> = const { RefCell::new(None) };
   static BUTTON: RefCell<Option<HeaderButton>> = const { RefCell::new(None) };
   static CALL_BUTTON_SHOWN: RefCell<Option<HeaderButton>> = const { RefCell::new(None) };
   static HOOKS: RefCell<Vec<Listener>> = const { RefCell::new(Vec::new()) };
}

fn switch(key: &str, default: bool) -> bool {
   match options::read(key) {
      options::Value::Switch(on) => on,
      _ => default,
   }
}

fn load_options() -> Options {
   Options {
      mutes:       switch("trackMutes", true),
      streams:     switch("trackStreams", true),
      cameras:     switch("trackCameras", true),
      side_handle: switch("showSideHandle", true),
      date_style:  match options::read("dateFormat") {
         options::Value::Text(style) => style,
         _ => "auto".to_owned(),
      },
   }
}

fn options() -> Options {
   OPTIONS.with_borrow_mut(|options| options.get_or_insert_with(load_options).clone())
}

fn define_settings() {
   let (sessions, events) = counts();
   let switch_spec = |key: &str, title: &str, description: &str| {
      OptionRow {
         key:     key.to_owned(),
         title:   title.to_owned(),
         about:   Some(description.to_owned()),
         control: Control::Switch(Switch {
            on:    true,
            holds: None,
         }),
      }
   };
   options::show(&[
      switch_spec(
         "trackCameras",
         "Track Camera Events",
         "Track when people turn their camera on or off during a call.",
      ),
      switch_spec(
         "trackStreams",
         "Track Stream Events",
         "Track when people start or stop screen sharing.",
      ),
      switch_spec(
         "trackMutes",
         "Track Mute Events",
         "Track when people mute, unmute, deafen, or undeafen themselves. Also enables total mute \
          time per user.",
      ),
      switch_spec(
         "showSideHandle",
         "Show Side Handle",
         "Show the small toggle handle on the right edge of the screen while you are in a voice \
          call.",
      ),
      OptionRow {
         key:     "dateFormat".to_owned(),
         title:   "Date Format".to_owned(),
         about:   Some(
            "How dates are displayed in dividers, history groupings and session details."
               .to_owned(),
         ),
         control: Control::Choice(options::Choice {
            offers: [
               ("auto", "Auto (your system locale)"),
               ("de", "24.05.2026 (German short)"),
               ("us", "05/24/2026 (US short)"),
               ("iso", "2026-05-24 (ISO)"),
               ("long-en", "24 May 2026 (English long)"),
               ("long-de", "24. Mai 2026 (German long)"),
            ]
            .into_iter()
            .map(|(value, label)| {
               options::Offer {
                  value: value.to_owned(),
                  label: label.to_owned(),
               }
            })
            .collect(),
            usual:  "auto".to_owned(),
         }),
      },
      OptionRow {
         key:     "open".to_owned(),
         title:   "Open Voice Timeline".to_owned(),
         about:   None,
         control: Control::Button(Some(Icon::Drawn(TIMELINE_ICON.to_owned()))),
      },
      OptionRow {
         key:     "wipe".to_owned(),
         title:   "Delete history".to_owned(),
         about:   Some(format!(
            "Voice history storage: {sessions} sessions \u{b7} {events} events recorded"
         )),
         control: Control::Button(None),
      },
   ]);
}

fn counts() -> (usize, usize) {
   let current = CURRENT.with_borrow(|current| {
      current
         .as_ref()
         .map_or((0, 0), |session| (1, session.moments.len()))
   });
   with_past(|past| {
      (
         past.len() + current.0,
         past
            .iter()
            .map(|session| session.moments.len())
            .sum::<usize>()
            + current.1,
      )
   })
}

const MONTHS_EN: [&str; 12] = [
   "January",
   "February",
   "March",
   "April",
   "May",
   "June",
   "July",
   "August",
   "September",
   "October",
   "November",
   "December",
];
const MONTHS_DE: [&str; 12] = [
   "Januar",
   "Februar",
   "März",
   "April",
   "Mai",
   "Juni",
   "Juli",
   "August",
   "September",
   "Oktober",
   "November",
   "Dezember",
];

fn full_date(at: u64) -> String {
   let (year, month, day) = clock::civil(clock::day(at));
   match options().date_style.as_str() {
      "de" => format!("{day:02}.{:02}.{year}", month + 1),
      "us" => format!("{:02}/{day:02}/{year}", month + 1),
      "iso" => format!("{year}-{:02}-{day:02}", month + 1),
      "long-de" => format!("{day:02}. {} {year}", MONTHS_DE[month]),
      "long-en" => format!("{day:02} {} {year}", MONTHS_EN[month]),
      _ => clock::date(at),
   }
}

fn day_text(at: u64) -> String {
   let german = matches!(options().date_style.as_str(), "de" | "long-de");
   let today = clock::day(app::clock());
   match clock::day(at) {
      day if day == today => (if german { "Heute" } else { "Today" }).to_owned(),
      day if day == today - 1 => (if german { "Gestern" } else { "Yesterday" }).to_owned(),
      _ => full_date(at),
   }
}

fn date_time(at: u64) -> String {
   format!("{} {}", full_date(at), clock::seconds(at))
}

fn duration(ms: u64) -> String {
   if ms < 1000 {
      return "\u{2014}".to_owned();
   }
   if ms < 60_000 {
      return format!("{}s", (ms + 500) / 1000);
   }
   if ms < 3_600_000 {
      return format!("{}m", (ms + 30_000) / 60_000);
   }
   let hours = ms / 3_600_000;
   let minutes = (ms % 3_600_000 + 30_000) / 60_000;
   if minutes == 0 {
      format!("{hours}h")
   } else {
      format!("{hours}h {minutes}m")
   }
}

fn with_past<R>(work: impl FnOnce(&mut Vec<Session>) -> R) -> R {
   PAST.with_borrow_mut(|past| {
      let list =
         past.get_or_insert_with(|| store::load::<Vec<Session>>(SESSIONS_KEY).unwrap_or_default());
      work(list)
   })
}

fn save_now() {
   let current = CURRENT.with_borrow(Clone::clone);
   let json = with_past(|past| {
      past.truncate(SESSION_LIMIT);
      let mut all = Vec::with_capacity(past.len() + 1);
      all.extend(current);
      all.extend(past.iter().cloned());
      all.to_json()
   });
   if let Err(err) = store::write(SESSIONS_KEY, &json) {
      app::warn(&format!("saving the timeline: {}", err.name()));
      screen::toast("Couldn't save the voice timeline");
   }
}

fn save_soon() {
   if !SAVING.replace(true) {
      app::later(HOOK_SAVE, 0);
   }
}

fn repair_saved() {
   let repaired = with_past(|past| {
      let mut touched = false;
      for session in past.iter_mut().filter(|session| session.end.is_none()) {
         let end = session
            .moments
            .last()
            .map_or(session.start, |moment| moment.at);
         let mut inside = Vec::new();
         for moment in &session.moments {
            match moment.kind {
               JOIN if !inside.contains(&moment.user) => inside.push(moment.user),
               LEAVE => inside.retain(|&user| user != moment.user),
               _ => {},
            }
         }
         for user in inside {
            session.moments.push(Moment {
               user,
               kind: LEAVE,
               at: end,
            });
         }
         session.end = Some(end);
         touched = true;
      }
      touched
   });
   if repaired {
      save_now();
   }
}

fn push(user: u64, kind: u8, at: u64) {
   let options = options();
   let wanted = match kind {
      MUTE | UNMUTE | DEAFEN | UNDEAFEN => options.mutes,
      STREAM | STREAM_END => options.streams,
      CAMERA | CAMERA_OFF => options.cameras,
      _ => true,
   };
   if !wanted {
      return;
   }
   let pushed = CURRENT.with_borrow_mut(|current| {
      let session = current.as_mut()?;
      if session.moments.len() >= MOMENT_LIMIT && kind != LEAVE {
         return None;
      }
      session.moments.push(Moment { user, kind, at });
      Some(())
   });
   if pushed.is_some() {
      save_soon();
   }
}

fn current_channel() -> Option<u64> {
   CURRENT.with_borrow(|current| current.as_ref().map(|session| session.channel))
}

fn close_leaves(channel: u64, at: u64) {
   let inside = STATES.with_borrow(|states| {
      states
         .iter()
         .filter(|(_, state)| state.channel == channel)
         .map(|(user, _)| *user)
         .collect::<Vec<_>>()
   });
   for user in inside {
      push(user, LEAVE, at);
   }
}

fn end_session(at: u64) {
   let Some(mut ended) = CURRENT.take() else {
      return;
   };
   ended.end = Some(at);
   with_past(|past| {
      past.insert(0, ended);
      past.truncate(SESSION_LIMIT);
   });
   save_now();
   sync_call_button();
}

fn push_flags(user: u64, state: &VoiceState, at: u64) {
   if state.mute {
      push(user, MUTE, at);
   }
   if state.deaf {
      push(user, DEAFEN, at);
   }
   if state.stream {
      push(user, STREAM, at);
   }
   if state.video {
      push(user, CAMERA, at);
   }
}

fn start_session(channel: u64, guild: Option<u64>, me: u64, at: u64) {
   CURRENT.set(Some(Session {
      channel,
      guild,
      title: "Unknown Channel".to_owned(),
      server: None,
      start: at,
      end: None,
      moments: Vec::new(),
   }));
   let already = STATES.with_borrow(|states| {
      states
         .iter()
         .filter(|(user, state)| **user != me && state.channel == channel)
         .map(|(user, state)| (*user, *state))
         .collect::<Vec<_>>()
   });
   for (user, state) in already {
      push(user, JOIN, at);
      push_flags(user, &state, at);
   }
   app::later(HOOK_TITLE, channel);
   sync_call_button();
}

fn diff(user: u64, next: Option<VoiceState>, at: u64) {
   let previous = STATES.with_borrow(|states| states.get(&user).copied());
   if previous == next {
      return;
   }
   let me = app::me();
   if me == Some(user) {
      match next {
         Some(state) if current_channel() != Some(state.channel) => {
            if let Some(old) = current_channel() {
               close_leaves(old, at);
               end_session(at);
            }
            start_session(state.channel, state.guild, user, at);
         },
         None => {
            if let Some(old) = current_channel() {
               close_leaves(old, at);
               end_session(at);
               store_state(user, None);
               refresh_page();
               return;
            }
         },
         _ => {},
      }
   }
   if let Some(channel) = current_channel() {
      let inside = next.is_some_and(|state| state.channel == channel);
      let was_inside = previous.is_some_and(|state| state.channel == channel);
      if inside && !was_inside {
         push(user, JOIN, at);
      } else if was_inside && !inside {
         push(user, LEAVE, at);
      }
      match (inside, previous, next) {
         (true, Some(before), Some(after)) if was_inside => {
            for (was, is, on, off) in [
               (before.mute, after.mute, MUTE, UNMUTE),
               (before.deaf, after.deaf, DEAFEN, UNDEAFEN),
               (before.stream, after.stream, STREAM, STREAM_END),
               (before.video, after.video, CAMERA, CAMERA_OFF),
            ] {
               if is && !was {
                  push(user, on, at);
               } else if was && !is {
                  push(user, off, at);
               }
            }
         },
         (true, _, Some(after)) => push_flags(user, &after, at),
         _ => {},
      }
   }
   store_state(user, next);
   refresh_page();
}

fn store_state(user: u64, next: Option<VoiceState>) {
   STATES.with_borrow_mut(|states| {
      match next {
         Some(state) => states.insert(user, state),
         None => states.remove(&user),
      };
   });
}

fn flag(json: &Tree, key: &str) -> bool {
   json
      .field(key)
      .and_then(|value| value.as_truth())
      .unwrap_or(false)
}

fn state_from(json: &Tree, guild: Option<u64>) -> Option<VoiceState> {
   Some(VoiceState {
      channel: json.id("channel_id")?,
      guild:   json.id("guild_id").or(guild),
      mute:    flag(json, "self_mute"),
      deaf:    flag(json, "self_deaf"),
      stream:  flag(json, "self_stream"),
      video:   flag(json, "self_video"),
   })
}

fn read(json: &Tree, guild: Option<u64>, at: u64) {
   match json.sort() {
      data::Kind::List => {
         for item in json.items() {
            read(&item, guild, at);
         }
      },
      data::Kind::Object => {
         let guild = json.id("guild_id").or(guild);
         if let Some(user) = json.id("user_id") {
            diff(user, state_from(json, guild), at);
            return;
         }
         if let Some(states) = json.at("voice_states") {
            let guild = json.id("id").or(guild);
            read(&states, guild, at);
         }
         if let Some(guilds) = json.at("guilds") {
            read(&guilds, None, at);
         }
      },
      _ => {},
   }
}

fn read_passive(json: &Tree, at: u64) {
   let Some(guild) = json.id("guild_id") else {
      return;
   };
   if let Some(updated) = json.at("updated_voice_states") {
      read(&updated, Some(guild), at);
   }
   for user in json
      .list("removed_voice_states")
      .iter()
      .filter_map(|user| user.as_id())
   {
      let here = STATES.with_borrow(|states| {
         states
            .get(&user)
            .is_some_and(|state| state.guild == Some(guild))
      });
      if here {
         diff(user, None, at);
      }
   }
}

fn cell_text(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Bytes(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Whole(number) => Some(number.to_string()),
      _ => None,
   }
   .filter(|text| !text.is_empty())
}

async fn query_row(query: &str, args: Vec<String>) -> Vec<Cell> {
   match past::ask(query.to_owned(), args).await {
      Ok(found) => found.rows.into_iter().next().unwrap_or_default(),
      Err(err) => {
         app::log(Level::Debug, &format!("reading the cache: {err}"));
         Vec::new()
      },
   }
}

async fn user_info(user: u64) -> Option<(String, Option<String>)> {
   let row = query_row(
      "SELECT json_extract(CAST(v AS TEXT), '$.global_name'), \
       json_extract(CAST(v AS TEXT), '$.username'), json_extract(CAST(v AS TEXT), '$.avatar') \
       FROM users WHERE k = ? LIMIT 1",
      vec![format!("{user:020}")],
   )
   .await;
   let name = cell_text(row.first()).or_else(|| cell_text(row.get(1)))?;
   Some((name, cell_text(row.get(2))))
}

async fn title_for(channel: u64) -> Option<(String, Option<String>)> {
   let row = query_row(
      "SELECT k, json_extract(CAST(v AS TEXT), '$.name'), json_extract(CAST(v AS TEXT), '$.type'), \
       json_extract(CAST(v AS TEXT), '$.recipient_ids[0]'), \
       json_extract(CAST(v AS TEXT), '$.recipients[0].id') \
       FROM channels WHERE k LIKE ? LIMIT 1",
      vec![format!("%:{channel:020}")],
   )
   .await;
   let guild = cell_text(row.first())
      .and_then(|key| key.split_once(':')?.0.parse::<u64>().ok())
      .filter(|&guild| guild != 0);
   let name = cell_text(row.get(1));
   let kind = cell_text(row.get(2)).and_then(|kind| kind.parse::<i64>().ok());
   if kind == Some(1) {
      let partner = cell_text(row.get(3))
         .or_else(|| cell_text(row.get(4)))
         .and_then(|id| id.parse::<u64>().ok());
      let who = match partner {
         Some(partner) => user_info(partner).await.map(|(name, _)| name),
         None => None,
      };
      return Some((
         who.map_or_else(|| "Direct Message".to_owned(), |who| format!("DM: {who}")),
         None,
      ));
   }
   if kind == Some(3) {
      return Some((name.unwrap_or_else(|| "Group DM".to_owned()), None));
   }
   let server = match guild {
      Some(guild) => {
         cell_text(
            query_row(
               "SELECT COALESCE(json_extract(CAST(v AS TEXT), '$.properties.name'), \
                json_extract(CAST(v AS TEXT), '$.name')) \
                FROM guilds WHERE k = ? LIMIT 1",
               vec![format!("{guild:020}")],
            )
            .await
            .first(),
         )
      },
      None => None,
   };
   Some((name.unwrap_or_else(|| "Unknown Channel".to_owned()), server))
}

async fn resolve_title(channel: u64) {
   let Some((title, server)) = title_for(channel).await else {
      return;
   };
   CURRENT.with_borrow_mut(|current| {
      if let Some(session) = current
         .as_mut()
         .filter(|session| session.channel == channel)
      {
         session.title = title;
         session.server = server;
      }
   });
   save_soon();
   refresh_page();
}

fn shown_sessions() -> Vec<Session> {
   let Some(view) = PAGE.with_borrow(|page| page.as_ref().map(|page| page.view)) else {
      return Vec::new();
   };
   let current = CURRENT.with_borrow(Clone::clone);
   match view {
      View::Live | View::Side => {
         let Some(current) = current else {
            return Vec::new();
         };
         let mut found = with_past(|past| {
            past
               .iter()
               .filter(|session| session.channel == current.channel)
               .cloned()
               .collect::<Vec<_>>()
         });
         found.push(current);
         found
      },
      View::Detail(start) => find_session(start).into_iter().collect(),
      View::History => Vec::new(),
   }
}

async fn resolve_names() {
   let wanted = shown_sessions()
      .iter()
      .flat_map(|session| session.moments.iter().map(|moment| moment.user))
      .collect::<HashSet<_>>();
   let missing = wanted
      .into_iter()
      .filter(|user| NAMES.with_borrow(|names| !names.contains_key(user)))
      .collect::<Vec<_>>();
   if missing.is_empty() {
      return;
   }
   for user in missing {
      let info = user_info(user)
         .await
         .unwrap_or_else(|| ("Unknown".to_owned(), None));
      NAMES.with_borrow_mut(|names| names.insert(user, info));
   }
   refresh_page();
}

fn name(user: u64) -> String {
   NAMES
      .with_borrow(|names| names.get(&user).map(|(name, _)| name.clone()))
      .unwrap_or_else(|| "Unknown".to_owned())
}

fn avatar(user: u64) -> String {
   match NAMES.with_borrow(|names| names.get(&user).and_then(|(_, hash)| hash.clone())) {
      Some(hash) => {
         let ext = if hash.starts_with("a_") {
            "gif"
         } else {
            "webp"
         };
         format!("https://cdn.discordapp.com/avatars/{user}/{hash}.{ext}?size=48")
      },
      None => {
         format!(
            "https://cdn.discordapp.com/embed/avatars/{}.png",
            (user >> 22) % 6
         )
      },
   }
}

fn verb(kind: u8) -> &'static str {
   match kind {
      JOIN => "joined",
      LEAVE => "left",
      MUTE => "muted themselves",
      UNMUTE => "unmuted",
      DEAFEN => "deafened",
      UNDEAFEN => "undeafened",
      STREAM => "started streaming",
      STREAM_END => "stopped streaming",
      CAMERA => "turned camera on",
      _ => "turned camera off",
   }
}

fn kind_color(kind: u8) -> u32 {
   match kind {
      JOIN => 0x0023_A55A,
      LEAVE => 0x0080_848E,
      MUTE | UNMUTE => 0x00F0_B232,
      DEAFEN | UNDEAFEN => 0x00F2_3F43,
      STREAM | STREAM_END => 0x00C4_A3FF,
      _ => 0x005E_B3FF,
   }
}

fn totals(session: &Session, moments: &[Moment]) -> Vec<(u64, Totals, bool)> {
   let end = session.end.unwrap_or_else(app::clock);
   let mut open: HashMap<(u64, u8), u64> = HashMap::new();
   let mut found: Vec<(u64, Totals, bool)> = Vec::new();
   let slot = |found: &mut Vec<(u64, Totals, bool)>, user: u64| -> usize {
      match found.iter().position(|(known, ..)| *known == user) {
         Some(at) => at,
         None => {
            found.push((user, Totals::default(), false));
            found.len() - 1
         },
      }
   };
   let add = |totals: &mut Totals, kind: u8, ms: u64| {
      match kind {
         JOIN => totals.in_call += ms,
         MUTE => totals.muted += ms,
         DEAFEN => totals.deafened += ms,
         STREAM => totals.streaming += ms,
         _ => totals.camera += ms,
      }
   };
   for moment in moments {
      let at = slot(&mut found, moment.user);
      match moment.kind {
         JOIN | MUTE | DEAFEN | STREAM | CAMERA => {
            open.entry((moment.user, moment.kind)).or_insert(moment.at);
            if moment.kind == JOIN {
               found[at].2 = true;
            }
            continue;
         },
         _ => {},
      }
      let closes: &[u8] = match moment.kind {
         LEAVE => &[JOIN, MUTE, DEAFEN, STREAM, CAMERA],
         UNMUTE => &[MUTE],
         UNDEAFEN => &[DEAFEN],
         STREAM_END => &[STREAM],
         _ => &[CAMERA],
      };
      if moment.kind == LEAVE {
         found[at].2 = false;
      }
      for &kind in closes {
         if let Some(since) = open.remove(&(moment.user, kind)) {
            add(&mut found[at].1, kind, moment.at.saturating_sub(since));
         }
      }
   }
   for ((user, kind), since) in open {
      let at = slot(&mut found, user);
      add(&mut found[at].1, kind, end.saturating_sub(since));
   }
   found.sort_by(|left, right| right.1.in_call.cmp(&left.1.in_call));
   found
}

struct Segment {
   joined:   u64,
   left:     Option<u64>,
   duration: u64,
}

fn segments(moments: &[Moment], until: u64) -> HashMap<u64, Vec<Segment>> {
   let mut found: HashMap<u64, Vec<Segment>> = HashMap::new();
   let mut inside: HashMap<u64, u64> = HashMap::new();
   for moment in moments {
      match moment.kind {
         JOIN => {
            inside.insert(moment.user, moment.at);
         },
         LEAVE => {
            if let Some(joined) = inside.remove(&moment.user) {
               found.entry(moment.user).or_default().push(Segment {
                  joined,
                  left: Some(moment.at),
                  duration: moment.at.saturating_sub(joined),
               });
            }
         },
         _ => {},
      }
   }
   for (user, joined) in inside {
      found.entry(user).or_default().push(Segment {
         joined,
         left: None,
         duration: until.saturating_sub(joined),
      });
   }
   found
}

fn image(url: &str, side: u32) -> Option<Node> {
   Node::new(
      0,
      &Part::Picture(Picture {
         url:    url.to_owned(),
         width:  side,
         height: side,
      }),
   )
   .ok()
}

fn section_title(column: &Node, title: &str) {
   build::add(column, build::text(title, Lettering::Label));
}

fn day_divider(column: &Node, at: u64) {
   build::add(column, build::text(&day_text(at), Lettering::Label));
}

fn segment_list(column: &Node, list: &[Segment]) {
   let mut last_day = None;
   for segment in list.iter().rev() {
      let day = clock::day(segment.joined);
      if last_day != Some(day) {
         day_divider(column, segment.joined);
         last_day = Some(day);
      }
      let Some(line) = kit::strip(0, Gap::Small) else {
         continue;
      };
      build::add(
         &line,
         build::text(&clock::seconds(segment.joined), Lettering::Label),
      );
      build::add(&line, build::text("\u{2192}", Lettering::Label));
      match segment.left {
         Some(left) => build::add(&line, build::text(&clock::seconds(left), Lettering::Label)),
         None => build::add(&line, build::colored("still in", Lettering::Label, GREEN)),
      }
      build::add(
         &line,
         build::text(&duration(segment.duration), Lettering::Normal),
      );
      column.put(&line, None);
   }
}

fn person_node(user: u64, still_in: bool, parts: &str, list: &[Segment]) -> Option<Node> {
   let row = Node::new(
      0,
      &Part::Row(Stack {
         gap:   Gap::Medium,
         align: Align::Start,
         wraps: false,
      }),
   )
   .ok()?;
   build::add(&row, image(&avatar(user), 24));
   let info = build::column(0, Gap::Tiny)?;
   let head = build::row(0, Gap::Small)?;
   build::add(&head, build::text(&name(user), Lettering::Normal));
   if still_in {
      build::add(&head, build::colored("\u{25cf}", Lettering::Label, GREEN));
   }
   info.put(&head, None);
   build::add(&info, build::text(parts, Lettering::Label));
   segment_list(&info, list);
   row.put(&info, None);
   Some(row)
}

fn event_node(moment: &Moment) -> Option<Node> {
   let entry = kit::strip(0, Gap::Medium)?;
   build::add(
      &entry,
      build::text(&clock::seconds(moment.at), Lettering::Label),
   );
   build::add(
      &entry,
      build::colored("\u{25cf}", Lettering::Label, kind_color(moment.kind)),
   );
   build::add(&entry, image(&avatar(moment.user), 24));
   if let Some(words) = kit::strip(0, Gap::Tiny) {
      build::add(&words, build::text(&name(moment.user), Lettering::Normal));
      build::add(&words, build::text(verb(moment.kind), Lettering::Normal));
      entry.put(&words, None);
   }
   Some(entry)
}

fn event_list(column: &Node, moments: &[Moment], newest_first: bool) {
   let mut last_day = None;
   let ordered: Vec<&Moment> = if newest_first {
      moments.iter().rev().take(ACTIVITY_SHOWN).collect()
   } else {
      moments.iter().take(ACTIVITY_SHOWN).collect()
   };
   for moment in ordered {
      let day = clock::day(moment.at);
      if last_day != Some(day) {
         day_divider(column, moment.at);
         last_day = Some(day);
      }
      build::add(column, event_node(moment));
   }
}

fn empty_node(title: &str, hint: Option<&str>) -> Option<Node> {
   let column = Node::new(
      0,
      &Part::Column(Stack {
         gap:   Gap::Tiny,
         align: Align::Middle,
         wraps: false,
      }),
   )
   .ok()?;
   build::add(&column, build::text(title, Lettering::Normal));
   if let Some(hint) = hint {
      build::add(&column, build::text(hint, Lettering::Quiet));
   }
   Some(column)
}

fn channel_head(column: &Node, session: &Session, right: &str) {
   let Some(head) = build::row(0, Gap::Medium) else {
      return;
   };
   if let Some(words) = build::column(0, Gap::Tiny) {
      build::add(&words, build::text(&session.title, Lettering::Title));
      if let Some(server) = &session.server {
         build::add(&words, build::text(server, Lettering::Quiet));
      }
      head.put(&words, None);
   }
   build::add(&head, build::text(right, Lettering::Quiet));
   column.put(&head, None);
}

fn live_node() -> Option<Node> {
   let column = build::column(0, Gap::Large)?;
   let Some(session) = CURRENT.with_borrow(Clone::clone) else {
      build::add(
         &column,
         empty_node(
            "Not in a voice call",
            Some("Join a voice channel to start recording events."),
         ),
      );
      return Some(column);
   };
   let at = app::clock();
   channel_head(
      &column,
      &session,
      &format!("{} so far", duration(at.saturating_sub(session.start))),
   );
   let mut events = with_past(|past| {
      past
         .iter()
         .filter(|other| other.channel == session.channel)
         .flat_map(|other| other.moments.iter().cloned())
         .collect::<Vec<_>>()
   });
   events.extend(session.moments.iter().cloned());
   events.sort_by_key(|moment| moment.at);
   let mut people = totals(&session, &session.moments);
   let visits = segments(&events, at);
   for user in visits.keys() {
      if !people.iter().any(|(known, ..)| known == user) {
         people.push((*user, Totals::default(), false));
      }
   }
   people.sort_by(|left, right| {
      right
         .2
         .cmp(&left.2)
         .then(right.1.in_call.cmp(&left.1.in_call))
   });
   if !people.is_empty() {
      build::add(&column, build::line());
      let section = build::column(0, Gap::Small)?;
      section_title(&section, &format!("PARTICIPANTS ({})", people.len()));
      for (user, totals, _) in &people {
         let list = visits.get(user).map_or(&[][..], Vec::as_slice);
         let still_in = list.iter().any(|segment| segment.left.is_none());
         let mut parts = Vec::new();
         if totals.in_call > 0 {
            parts.push(format!("{} in call", duration(totals.in_call)));
         }
         if !list.is_empty() {
            parts.push(format!(
               "{} {}",
               list.len(),
               if list.len() == 1 { "visit" } else { "visits" }
            ));
         }
         for (ms, what) in [
            (totals.muted, "muted"),
            (totals.streaming, "streaming"),
            (totals.camera, "on camera"),
         ] {
            if ms > 0 {
               parts.push(format!("{} {what}", duration(ms)));
            }
         }
         if parts.is_empty() {
            parts.push("not in call right now".to_owned());
         }
         build::add(
            &section,
            person_node(*user, still_in, &parts.join(" \u{b7} "), list),
         );
      }
      column.put(&section, None);
   }
   build::add(&column, build::line());
   let section = build::column(0, Gap::Tiny)?;
   section_title(&section, "ACTIVITY");
   if events.is_empty() {
      build::add(
         &section,
         build::text("Waiting for activity\u{2026}", Lettering::Quiet),
      );
   } else {
      event_list(&section, &events, true);
   }
   column.put(&section, None);
   Some(column)
}

fn history_node(page: &mut Page) -> Option<Node> {
   let column = build::column(0, Gap::Large)?;
   let mut sessions = with_past(|past| past.clone());
   if let Some(current) = CURRENT.with_borrow(Clone::clone) {
      sessions.insert(0, current);
   }
   if sessions.is_empty() {
      build::add(
         &column,
         empty_node(
            "No voice sessions recorded yet",
            Some(
               "Join a voice channel \u{2014} the plugin will start recording from that point on.",
            ),
         ),
      );
      return Some(column);
   }
   let mut day_list: Option<Node> = None;
   let mut day_card: Option<Node> = None;
   let mut last_day = None;
   for session in &sessions {
      let day = clock::day(session.start);
      if last_day != Some(day) {
         if let Some(done) = day_list.take() {
            column.put(&done, None);
         }
         let list = build::column(0, Gap::Small)?;
         day_divider(&list, session.start);
         let card = build::card(None, None)?;
         list.put(&card, None);
         day_list = Some(list);
         day_card = Some(card);
         last_day = Some(day);
      } else if let Some(card) = &day_card {
         build::add(card, build::line());
      }
      let Ok(index) = u32::try_from(page.rows.len()) else {
         break;
      };
      page.rows.push(session.start);
      let line = kit::strip(0, Gap::Medium)?;
      build::add(&line, build::text(&session.title, Lettering::Normal));
      if let Some(server) = &session.server {
         build::add(&line, build::text(server, Lettering::Quiet));
      }
      let end = session.end.unwrap_or_else(app::clock);
      build::add(
         &line,
         build::text(
            &format!(
               "{} \u{b7} {}",
               clock::time(session.start),
               duration(end.saturating_sub(session.start))
            ),
            Lettering::Quiet,
         ),
      );
      if session.end.is_none() {
         build::add(&line, build::badge("live", GREEN));
      }
      build::add(
         &line,
         build::button(OPEN_ROWS + index, "Open \u{2192}", ButtonLook::Bare),
      );
      if let Some(card) = &day_card {
         card.put(&line, None);
      }
   }
   if let Some(done) = day_list {
      column.put(&done, None);
   }
   Some(column)
}

fn find_session(start: u64) -> Option<Session> {
   CURRENT
      .with_borrow(|current| {
         current
            .as_ref()
            .filter(|session| session.start == start)
            .cloned()
      })
      .or_else(|| with_past(|past| past.iter().find(|session| session.start == start).cloned()))
}

fn detail_node(start: u64) -> Option<Node> {
   let session = find_session(start)?;
   let column = build::column(0, Gap::Large)?;
   let bar = build::row(0, Gap::Small)?;
   build::add(
      &bar,
      build::button(BACK, "\u{2190} Back", ButtonLook::Second),
   );
   if session.end.is_some() {
      build::add(
         &bar,
         build::button(DELETE_SHOWN, "Delete session", ButtonLook::Danger),
      );
   }
   column.put(&bar, None);
   let end = session.end.unwrap_or_else(app::clock);
   let words = build::column(0, Gap::Tiny)?;
   build::add(&words, build::text(&session.title, Lettering::Title));
   if let Some(server) = &session.server {
      build::add(&words, build::text(server, Lettering::Quiet));
   }
   build::add(
      &words,
      build::text(
         &format!(
            "{} \u{2192} {} \u{b7} {} total",
            date_time(session.start),
            session.end.map_or_else(|| "ongoing".to_owned(), date_time),
            duration(end.saturating_sub(session.start))
         ),
         Lettering::Quiet,
      ),
   );
   column.put(&words, None);
   let section = build::column(0, Gap::Medium)?;
   section_title(&section, "Participants");
   let people = totals(&session, &session.moments);
   if people.is_empty() {
      build::add(
         &section,
         build::text("No participants tracked", Lettering::Quiet),
      );
   }
   let visits = segments(&session.moments, end);
   for (user, totals, _) in &people {
      let list = visits.get(user).map_or(&[][..], Vec::as_slice);
      let mut parts = vec![format!("{} total", duration(totals.in_call))];
      if list.len() > 1 {
         parts.push(format!("{} visits", list.len()));
      }
      for (ms, what) in [
         (totals.muted, "muted"),
         (totals.deafened, "deafened"),
         (totals.streaming, "streaming"),
         (totals.camera, "on camera"),
      ] {
         if ms > 0 {
            parts.push(format!("{} {what}", duration(ms)));
         }
      }
      build::add(
         &section,
         person_node(*user, false, &parts.join(" \u{b7} "), list),
      );
   }
   column.put(&section, None);
   let section = build::column(0, Gap::Small)?;
   section_title(&section, "Timeline");
   if session.moments.is_empty() {
      build::add(
         &section,
         build::text("No events recorded", Lettering::Quiet),
      );
   } else {
      event_list(&section, &session.moments, false);
   }
   column.put(&section, None);
   Some(column)
}

fn refresh_page() {
   PAGE.with_borrow_mut(|page| {
      let Some(page) = page.as_mut() else {
         return;
      };
      page.rows.clear();
      let fresh = match page.view {
         View::Live | View::Side => live_node(),
         View::History => history_node(page),
         View::Detail(start) => {
            detail_node(start).or_else(|| {
               page.view = View::History;
               history_node(page)
            })
         },
      };
      let Some(fresh) = fresh else {
         return;
      };
      let wants_tabs = matches!(page.view, View::Live | View::History);
      if let Some(tabs) = &page.tabs
         && wants_tabs != page.tabs_on
      {
         if wants_tabs {
            page.root.put(tabs, Some(&page.body));
            let _ = tabs.change(&Part::Segments(tab_select(page.view)));
         } else {
            page.root.take(tabs);
         }
         page.tabs_on = wants_tabs;
      }
      if let Some(old) = page.content.take() {
         page.body.take(&old);
      }
      page.body.put(&fresh, None);
      page.content = Some(fresh);
   });
}

fn show(view: View) {
   PAGE.with_borrow_mut(|page| {
      if let Some(page) = page.as_mut() {
         page.view = view;
      }
   });
   refresh_page();
   app::later(HOOK_NAMES, 0);
}

fn tab_select(view: View) -> Pick {
   Pick {
      offers: [("live", "Live"), ("history", "History")]
         .into_iter()
         .map(|(value, label)| {
            Offer {
               value: value.to_owned(),
               label: label.to_owned(),
            }
         })
         .collect(),
      chosen: Some(
         if view == View::History {
            "history"
         } else {
            "live"
         }
         .to_owned(),
      ),
   }
}

fn open_page(side: bool) {
   PAGE.set(None);
   let view = if side || CURRENT.with_borrow(Option::is_some) {
      if side { View::Side } else { View::Live }
   } else {
      View::History
   };
   let opened = (|| {
      let root = build::column(PAGE_ROOT, Gap::Medium)?;
      let tabs = if side {
         None
      } else {
         let select = tab_select(view);
         let tabs = Node::new(TABS, &Part::Segments(select.clone()))
            .or_else(|_| Node::new(TABS, &Part::Dropdown(select)))
            .ok()?;
         root.put(&tabs, None);
         Some(tabs)
      };
      let body = build::scroll()?;
      root.put(&body, None);
      let mounted = screen::open_dialog(
         &Dialog {
            title:    if side {
               "Live Voice Timeline"
            } else {
               "Voice Activity Timeline"
            }
            .to_owned(),
            subtitle: None,
            size:     if side {
               DialogSize::Side
            } else {
               DialogSize::Large
            },
         },
         &root,
         None,
      )
      .ok()?;
      Some(Page {
         _mounted: mounted,
         root,
         tabs_on: tabs.is_some(),
         tabs,
         body,
         content: None,
         view,
         rows: Vec::new(),
      })
   })();
   match opened {
      Some(page) => {
         PAGE.set(Some(page));
         refresh_page();
         app::later(HOOK_NAMES, 0);
      },
      None => screen::toast("Couldn't open the voice timeline"),
   }
}

fn delete_session(start: u64) {
   let removed = with_past(|past| {
      let before = past.len();
      past.retain(|session| session.start != start);
      before != past.len()
   });
   if removed {
      save_now();
      define_settings();
      screen::toast("Session deleted");
   } else {
      screen::toast("That session is already gone");
   }
}

async fn ask(text: &str) -> bool {
   let picked = screen::ask(
      None,
      Some(text.to_owned()),
      screen::risky_or_cancel("Delete"),
   )
   .await;
   picked == Some(0)
}

async fn wipe_all() {
   if !ask("Delete all stored voice timeline history? This cannot be undone.").await {
      return;
   }
   with_past(Vec::clear);
   save_now();
   define_settings();
   refresh_page();
   screen::toast("Voice history deleted");
}

fn row_start(tag: u32, base: u32) -> Option<u64> {
   PAGE.with_borrow(|page| {
      page
         .as_ref()?
         .rows
         .get(usize::try_from(tag - base).ok()?)
         .copied()
   })
}

fn sync_call_button() {
   let wanted = options().side_handle && CURRENT.with_borrow(Option::is_some);
   if !wanted {
      CALL_BUTTON_SHOWN.set(None);
      return;
   }
   if CALL_BUTTON_SHOWN.with_borrow(Option::is_some) {
      return;
   }
   let made = Node::new(
      CALL_BUTTON,
      &build::face(
         "Timeline",
         ButtonLook::Pill,
         Some(Icon::Drawn(TIMELINE_ICON.to_owned())),
      ),
   )
   .and_then(|node| Ok((screen::place(Slot::AccountActions, &node)?, node)));
   match made {
      Ok((mounted, node)) => {
         CALL_BUTTON_SHOWN.set(Some(HeaderButton {
            _node:    node,
            _mounted: mounted,
         }));
      },
      Err(err) => app::note(&format!("no call button: {}", err.name())),
   }
}

fn sync_button() {
   if BUTTON.with_borrow(Option::is_some) {
      return;
   }
   let made = Node::new(
      CHAT_BUTTON,
      &build::face(
         "Voice Activity Timeline",
         ButtonLook::Symbol,
         Some(Icon::Drawn(TIMELINE_ICON.to_owned())),
      ),
   )
   .and_then(|node| Ok((screen::place(Slot::ComposerActions, &node)?, node)));
   match made {
      Ok((mounted, node)) => {
         BUTTON.set(Some(HeaderButton {
            _node:    node,
            _mounted: mounted,
         }));
      },
      Err(err) => app::note(&format!("no chat button: {}", err.name())),
   }
}

struct VoiceTimeline;

#[velacord_sdk::plugin(
   description: "Records every voice call you join with detailed timeline events: who joined, left, muted, deafened, streamed, or turned their camera on. Click the chat icon for a full session history, or use the Timeline button in the call panel while in a call to peek at the live timeline.",
   warning: "Saves your last 40 voice calls on this PC: who was there and when they muted, streamed, used their camera or left",
   version: "1.2.5",
   author: "Velacord",
)]
impl Plugin for VoiceTimeline {
   async fn start() -> Result<(), String> {
      define_settings();
      OPTIONS.set(Some(load_options()));
      repair_saved();
      let all = Only::ALL;
      let mut hooks = vec![events::listen(
         HOOK_VOICE,
         events::Event::VoiceStateUpdate,
         all,
      )?];
      for (hook, event) in [
         (HOOK_CALL, events::Event::CallCreate.name()),
         (HOOK_CALL_DELETE, events::Event::CallDelete.name()),
         (HOOK_GUILD, events::Event::GuildCreate.name()),
         (HOOK_SUPPLEMENTAL, events::Event::ReadySupplemental.name()),
         (HOOK_PASSIVE, events::Event::PassiveUpdateV2.name()),
      ] {
         match events::listen(hook, event, all) {
            Ok(subscription) => hooks.push(subscription),
            Err(err) => app::note(&format!("{event} is not followed: {err:?}")),
         }
      }
      HOOKS.set(hooks);
      sync_button();
      Ok(())
   }

   async fn heard(tag: u32, payload: &Heard) {
      let json = payload;
      let at = app::clock();
      match tag {
         HOOK_PASSIVE => read_passive(&json, at),
         HOOK_CALL_DELETE => {
            let Some(channel) = json.id("channel_id") else {
               return;
            };
            if json.truth("unavailable") == Some(true) {
               return;
            }
            let inside = STATES.with_borrow(|states| {
               states
                  .iter()
                  .filter(|(_, state)| state.channel == channel)
                  .map(|(user, _)| *user)
                  .collect::<Vec<_>>()
            });
            for user in inside {
               diff(user, None, at);
            }
         },
         _ => read(&json, None, at),
      }
      if CURRENT.with_borrow(Option::is_some) {
         app::later(HOOK_NAMES, 0);
      }
   }

   async fn later(tag: u32, id: u64) {
      match tag {
         HOOK_SAVE => {
            app::sleep(SAVE_DELAY_MS).await;
            SAVING.set(false);
            save_now();
         },
         HOOK_TITLE => resolve_title(id).await,
         HOOK_NAMES => resolve_names().await,
         _ => {},
      }
   }

   async fn changed(key: String, _value: options::Value) {
      OPTIONS.set(Some(load_options()));
      if key == "showSideHandle" {
         sync_call_button();
      }
      refresh_page();
   }

   async fn pressed(key: String) {
      match key.as_str() {
         "open" => open_page(false),
         "wipe" => wipe_all().await,
         _ => {},
      }
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      match (tag, event) {
         (PAGE_ROOT, Touch::Closed) => PAGE.set(None),
         (CHAT_BUTTON, Touch::Pressed) => open_page(false),
         (CALL_BUTTON, Touch::Pressed) => open_page(true),
         (TABS, Touch::Typed(value)) => {
            show(if value == "history" {
               View::History
            } else {
               View::Live
            });
         },
         (BACK, Touch::Pressed) => show(View::History),
         (DELETE_SHOWN, Touch::Pressed) => {
            let shown = PAGE.with_borrow(|page| page.as_ref().map(|page| page.view));
            if let Some(View::Detail(start)) = shown
               && ask("Delete this session and its events?").await
            {
               delete_session(start);
               show(View::History);
            }
         },
         (tag, Touch::Pressed) if tag >= OPEN_ROWS => {
            if let Some(start) = row_start(tag, OPEN_ROWS) {
               show(View::Detail(start));
            }
         },
         _ => {},
      }
   }
}
