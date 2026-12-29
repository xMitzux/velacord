use std::{
   cell::{
      Cell as Flag,
      RefCell,
   },
   collections::{
      BTreeSet,
      HashMap,
      HashSet,
   },
};

use velacord_sdk::{
   Tree,
   Trouble,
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
   },
   past::{
      self,
      Cell,
   },
   screen,
   sound::{
      self,
      Clip,
   },
   store,
   tone::{
      SAMPLE_RATE,
      wav,
   },
};

const SESSIONS_REPLACE: &str = "SESSIONS_REPLACE";
const DM_KEYS: &str = "00000000000000000000:%";
const KNOWN_DEVICES: &str = "knownDevices";
const SETTLE_MS: u32 = 3000;
const NOT_READY_RETRY_MS: u32 = 2000;
const DAY_MS: i64 = 86_400_000;
const QUIET: u8 = 5;
const LOUDNESS: f32 = 0.55;
const RISE_SECONDS: f32 = 0.03;
const RING_SECONDS: f32 = 0.8;

const ROLES: &str = "roles";
const TIMEOUT: &str = "timeout";
const GROUPS: &str = "groups";
const DEVICES: &str = "devices";
const VOLUME: &str = "volume";
const TEST: &str = "test";

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Member,
   Channel,
   Sessions,
   Ready,
   Learn,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Alarm {
   Roles,
   Timeout,
   Group,
   Device,
}

impl Alarm {
   const fn switch(self) -> &'static str {
      match self {
         Self::Roles => ROLES,
         Self::Timeout => TIMEOUT,
         Self::Group => GROUPS,
         Self::Device => DEVICES,
      }
   }

   const fn notes(self) -> &'static [(f32, f32)] {
      match self {
         Self::Roles => &[(523.25, 0.0), (659.25, 0.18)],
         Self::Timeout => &[(523.25, 0.0), (392.0, 0.24)],
         Self::Group => &[(440.0, 0.0), (554.37, 0.15), (659.25, 0.3)],
         Self::Device => &[(587.33, 0.0), (440.0, 0.22), (587.33, 0.44)],
      }
   }

   fn sound(self) -> Vec<u8> {
      wav(&chime(self.notes()))
   }
}

fn bell(hz: f32, at: f32) -> f32 {
   if !(0.0..RING_SECONDS).contains(&at) {
      return 0.0;
   }
   let turn = at * hz * std::f32::consts::TAU;
   let rise = (at / RISE_SECONDS).min(1.0);
   let rise = rise * rise * (3.0 - 2.0 * rise);
   let end = ((RING_SECONDS - at) / RISE_SECONDS).min(1.0);
   let overtone = 0.12 * (turn * 2.0).sin() * (-9.0 * at).exp();
   (turn.sin() * (-5.0 * at).exp() + overtone) * rise * end
}

#[expect(
   clippy::cast_possible_truncation,
   clippy::cast_precision_loss,
   clippy::cast_sign_loss,
   reason = "a chime is about a second long and stays inside the i16 range"
)]
fn chime(notes: &[(f32, f32)]) -> Vec<i16> {
   let rate = SAMPLE_RATE as f32;
   let last = notes.iter().fold(0.0_f32, |last, note| last.max(note.1));
   (0..((last + RING_SECONDS) * rate) as usize)
      .map(|index| {
         let at = index as f32 / rate;
         let mixed = notes
            .iter()
            .map(|&(hz, start)| bell(hz, at - start))
            .sum::<f32>();
         (mixed * LOUDNESS * f32::from(i16::MAX)) as i16
      })
      .collect()
}

#[derive(Clone, Default, PartialEq, Eq)]
struct Membership {
   roles:         BTreeSet<u64>,
   timeout_until: Option<u64>,
}

#[derive(Default)]
struct State {
   members:      HashMap<u64, Membership>,
   groups:       HashSet<u64>,
   devices:      BTreeSet<String>,
   devices_seen: bool,
   hooks:        Vec<Listener>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
   static WARNED: Flag<bool> = const { Flag::new(false) };
   static ROUND: Flag<u64> = const { Flag::new(0) };
}

fn switch(key: &str, title: &str, description: &str) -> OptionRow {
   OptionRow {
      key:     key.to_owned(),
      title:   title.to_owned(),
      about:   Some(description.to_owned()),
      control: Control::Switch(Switch {
         on:    true,
         holds: None,
      }),
   }
}

fn define_settings() {
   options::show(&[
      switch(
         ROLES,
         "Your roles change",
         "When you get or lose a role in a server",
      ),
      switch(
         TIMEOUT,
         "You get timed out",
         "When a server stops you from chatting for a while",
      ),
      switch(
         GROUPS,
         "Someone adds you to a group",
         "When another person puts you into a group chat",
      ),
      switch(
         DEVICES,
         "A new kind of device signs in",
         "When your account is used on a device type that was not seen before, like a phone or a browser",
      ),
      OptionRow {
         key:     VOLUME.to_owned(),
         title:   "Volume".to_owned(),
         about:   Some("From 0 to 100".to_owned()),
         control: Control::Number(f64::from(QUIET)),
      },
      OptionRow {
         key:     TEST.to_owned(),
         title:   "Play test sound".to_owned(),
         about:   Some("Plays the chime you hear when your roles change".to_owned()),
         control: Control::Button(None),
      },
   ]);
}

fn wanted(alarm: Alarm) -> bool {
   !matches!(options::read(alarm.switch()), options::Value::Switch(false))
}

#[expect(
   clippy::cast_possible_truncation,
   clippy::cast_sign_loss,
   reason = "clamped to 0..=100 first"
)]
fn volume() -> u8 {
   match options::read(VOLUME) {
      options::Value::Number(number) if number.is_finite() => {
         number.clamp(0.0, 100.0).round() as u8
      },
      _ => QUIET,
   }
}

async fn sound(alarm: Alarm) {
   match sound::play(Clip::Bytes(alarm.sound()), volume()).await {
      Ok(()) | Err(Trouble::Busy) => {},
      Err(err) => {
         app::warn(&format!("security-sounds: play: {}", err.name()));
         if !WARNED.replace(true) {
            screen::toast("Security Sounds can't play sounds on this computer");
         }
      },
   }
}

async fn alert(alarm: Alarm, text: &str) {
   if !wanted(alarm) {
      return;
   }
   screen::toast(text);
   sound(alarm).await;
}

fn number(value: &Tree) -> Option<u64> {
   value
      .as_id()
      .or_else(|| value.as_text()?.trim().parse().ok())
}

fn cell_text(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Bytes(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Whole(number) => Some(number.to_string()),
      _ => None,
   }
   .filter(|text| !text.trim().is_empty())
}

fn cell_id(cell: Option<&Cell>) -> Option<u64> {
   match cell? {
      Cell::Whole(number) => u64::try_from(*number).ok(),
      other => cell_text(Some(other))?.trim().parse().ok(),
   }
}

fn digits(text: &str) -> Option<i64> {
   if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
      return None;
   }
   text.parse().ok()
}

fn new_year(year: i64) -> i64 {
   let whole = year - 1;
   whole * 365 + whole.div_euclid(4) - whole.div_euclid(100) + whole.div_euclid(400) - 719_162
}

fn month_lengths(year: i64) -> [i64; 12] {
   let february = new_year(year + 1) - new_year(year) - 337;
   [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31]
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
   let before = usize::try_from(month - 1).unwrap_or(0);
   new_year(year) + month_lengths(year).iter().take(before).sum::<i64>() + day - 1
}

fn parse_time(text: &str) -> Option<u64> {
   let (date, rest) = text.split_once('T')?;
   let mut date_parts = date.split('-');
   let year = digits(date_parts.next()?)?;
   let month = digits(date_parts.next()?)?;
   let day = digits(date_parts.next()?)?;
   let clock_end = rest.find(['+', '-', 'Z']).unwrap_or(rest.len());
   let (clock, zone) = rest.split_at(clock_end);
   let clock = clock.split('.').next()?;
   let mut clock_parts = clock.split(':');
   let hour = digits(clock_parts.next()?)?;
   let minute = digits(clock_parts.next()?)?;
   let second = clock_parts.next().and_then(digits).unwrap_or(0);
   let zone_minutes = match zone.as_bytes().first() {
      Some(b'+' | b'-') => {
         let sign = if zone.starts_with('-') { -1 } else { 1 };
         let (hours, minutes) = zone[1..].split_once(':').unwrap_or((&zone[1..], "0"));
         sign * (digits(hours)? * 60 + digits(minutes)?)
      },
      _ => 0,
   };
   let seconds = days_from_civil(year, month, day) * 86_400 + hour * 3600 + minute * 60 + second
      - zone_minutes * 60;
   u64::try_from(seconds).ok().map(|seconds| seconds * 1000)
}

fn clock(at: u64) -> String {
   let offset = i64::from(app::utc_offset(at).unwrap_or(0)) * 1000;
   let local = i64::try_from(at).unwrap_or(0) + offset;
   let ms = local.rem_euclid(DAY_MS);
   format!("{:02}:{:02}", ms / 3_600_000, ms / 60_000 % 60)
}

fn membership_of(member: &Tree) -> Membership {
   let roles = member
      .at("roles")
      .map(|roles| roles.items().iter().filter_map(number).collect())
      .unwrap_or_default();
   let timeout_until = member
      .text("communication_disabled_until")
      .and_then(|until| parse_time(&until));
   Membership {
      roles,
      timeout_until,
   }
}

fn device_kind(session: &Tree) -> Option<String> {
   if session.text("session_id").as_deref() == Some("all") {
      return None;
   }
   let info = session.at("client_info")?;
   let client = info.text("client").unwrap_or_default();
   let os = info.text("os").unwrap_or_default();
   let (client, os) = (client.trim().to_lowercase(), os.trim().to_lowercase());
   if client.is_empty() || client == "unknown" {
      return None;
   }
   Some(format!("{client}/{os}"))
}

fn device_kinds(sessions: &Tree) -> BTreeSet<String> {
   sessions.items().iter().filter_map(device_kind).collect()
}

fn device_name(kind: &str) -> String {
   let (client, os) = kind.split_once('/').unwrap_or((kind, ""));
   let os = match os {
      "windows" => "Windows",
      "macos" | "mac os x" | "osx" => "macOS",
      "linux" => "Linux",
      "android" => "Android",
      "ios" => "iOS",
      "" | "unknown" => "",
      other => other,
   };
   let client = match client {
      "desktop" => "the desktop app",
      "mobile" => "a phone",
      "web" => "a browser",
      "embedded" => "a console",
      _ => "a device",
   };
   if os.is_empty() {
      client.to_owned()
   } else {
      format!("{client} on {os}")
   }
}

fn load_known_devices() -> BTreeSet<String> {
   store::load::<Tree>(KNOWN_DEVICES)
      .map(|list| list.items().iter().filter_map(Tree::as_text).collect())
      .unwrap_or_default()
}

fn save_known_devices(devices: &BTreeSet<String>) {
   let list = devices
      .iter()
      .map(|kind| format!("\"{}\"", kind.replace(['"', '\\'], "")))
      .collect::<Vec<_>>()
      .join(",");
   if let Err(err) = store::write(KNOWN_DEVICES, &format!("[{list}]")) {
      app::warn(&format!("security-sounds: saving devices: {}", err.name()));
   }
}

fn learn_devices(kinds: BTreeSet<String>) -> Vec<String> {
   let (first, fresh, all) = STATE.with_borrow_mut(|state| {
      let first = !std::mem::replace(&mut state.devices_seen, true);
      let fresh = kinds
         .into_iter()
         .filter(|kind| state.devices.insert(kind.clone()))
         .collect::<Vec<_>>();
      (first, fresh, state.devices.clone())
   });
   if !fresh.is_empty() {
      save_known_devices(&all);
   }
   if first { Vec::new() } else { fresh }
}

async fn lookup(query: &str, key: String) -> Option<String> {
   let rows = past::ask(query.to_owned(), vec![key]).await.ok()?;
   cell_text(rows.rows.first()?.first())
}

async fn server_name(guild: u64) -> String {
   lookup(
      "SELECT coalesce(json_extract(CAST(v AS TEXT), '$.properties.name'), \
       json_extract(CAST(v AS TEXT), '$.name')) FROM guilds WHERE k = ? LIMIT 1",
      format!("{guild:020}"),
   )
   .await
   .unwrap_or_else(|| "a server".to_owned())
}

fn person_name(user: &Tree) -> Option<String> {
   ["global_name", "username"].into_iter().find_map(|key| {
      user
         .field(key)?
         .as_text()
         .filter(|name| !name.trim().is_empty())
   })
}

async fn user_name(user: u64) -> String {
   lookup(
      "SELECT coalesce(json_extract(CAST(v AS TEXT), '$.global_name'), \
       json_extract(CAST(v AS TEXT), '$.username')) FROM users WHERE k = ? LIMIT 1",
      format!("{user:020}"),
   )
   .await
   .unwrap_or_else(|| "Someone".to_owned())
}

async fn learn_from_database(me: u64) {
   match past::ask(
      "SELECT k, CAST(v AS TEXT) FROM members WHERE k LIKE ?".to_owned(),
      vec![format!("%:{me:020}")],
   )
   .await
   {
      Ok(rows) => {
         let learned = rows
            .rows
            .iter()
            .filter_map(|row| {
               let key = cell_text(row.first())?;
               let guild = key.split(':').next()?.trim().parse::<u64>().ok()?;
               let member = Tree::parse(&cell_text(row.get(1))?)?;
               Some((guild, membership_of(&member)))
            })
            .collect::<Vec<_>>();
         STATE.with_borrow_mut(|state| {
            for (guild, membership) in learned {
               state.members.entry(guild).or_insert(membership);
            }
         });
      },
      Err(err) => app::warn(&format!("security-sounds: reading memberships: {err}")),
   }
   match past::ask(
      "SELECT substr(k, 22) FROM channels WHERE k LIKE ? AND json_extract(CAST(v AS TEXT), \
       '$.type') = 3"
         .to_owned(),
      vec![DM_KEYS.to_owned()],
   )
   .await
   {
      Ok(rows) => {
         let groups = rows
            .rows
            .iter()
            .filter_map(|row| cell_id(row.first()))
            .collect::<Vec<_>>();
         STATE.with_borrow_mut(|state| state.groups.extend(groups));
      },
      Err(err) => app::warn(&format!("security-sounds: reading groups: {err}")),
   }
}

fn learn_from_ready(json: &Tree, me: u64) {
   let guilds = json.list("guilds");
   let merged = json.list("merged_members");
   let mut members = HashMap::new();
   for (guild, entries) in guilds.iter().zip(merged.iter()) {
      let Some(guild) = guild.at("id").and_then(|id| number(&id)) else {
         continue;
      };
      let mine = entries
         .items()
         .into_iter()
         .find(|member| member.at("user_id").and_then(|id| number(&id)) == Some(me));
      if let Some(member) = mine {
         members.insert(guild, membership_of(&member));
      }
   }
   let groups = json
      .list("private_channels")
      .iter()
      .filter(|channel| channel.whole("type") == Some(3))
      .filter_map(|channel| channel.at("id").and_then(|id| number(&id)))
      .collect::<Vec<_>>();
   STATE.with_borrow_mut(|state| {
      state.members = members;
      state.groups.extend(groups);
   });
   if let Some(sessions) = json.at("sessions")
      && sessions.sort() == data::Kind::List
   {
      let kinds = device_kinds(&sessions);
      STATE.with_borrow_mut(|state| state.devices.extend(kinds));
   }
}

fn role_text(gained: usize, lost: usize, server: &str) -> String {
   match (gained, lost) {
      (1, 0) => format!("You got a new role in {server}"),
      (count, 0) => format!("You got {count} new roles in {server}"),
      (0, 1) => format!("You lost a role in {server}"),
      (0, count) => format!("You lost {count} roles in {server}"),
      _ => format!("Your roles changed in {server}"),
   }
}

async fn member_updated(json: &Tree) {
   let Some(me) = app::me() else {
      return;
   };
   if json.at("user").and_then(|user| number(&user.at("id")?)) != Some(me) {
      return;
   }
   let Some(guild) = json.at("guild_id").and_then(|id| number(&id)) else {
      return;
   };
   let fresh = membership_of(json);
   let Some(before) = STATE.with_borrow_mut(|state| state.members.insert(guild, fresh.clone()))
   else {
      return;
   };
   let at = app::clock();
   let was_timed_out = before.timeout_until.is_some_and(|until| until > at);
   if let Some(until) = fresh.timeout_until.filter(|until| *until > at)
      && !was_timed_out
   {
      let server = server_name(guild).await;
      alert(
         Alarm::Timeout,
         &format!("You were timed out in {server} until {}", clock(until)),
      )
      .await;
   }
   let gained = fresh.roles.difference(&before.roles).count();
   let lost = before.roles.difference(&fresh.roles).count();
   if gained + lost > 0 {
      let server = server_name(guild).await;
      alert(Alarm::Roles, &role_text(gained, lost, &server)).await;
   }
}

async fn channel_created(json: &Tree) {
   if json.whole("type") != Some(3) {
      return;
   }
   let Some(channel) = json.at("id").and_then(|id| number(&id)) else {
      return;
   };
   if !STATE.with_borrow_mut(|state| state.groups.insert(channel)) {
      return;
   }
   let Some(me) = app::me() else {
      return;
   };
   let Some(owner) = json.at("owner_id").and_then(|id| number(&id)) else {
      return;
   };
   if owner == me {
      return;
   }
   let from_payload = json
      .list("recipients")
      .iter()
      .find(|user| user.at("id").and_then(|id| number(&id)) == Some(owner))
      .and_then(person_name);
   let name = match from_payload {
      Some(name) => name,
      None => user_name(owner).await,
   };
   alert(Alarm::Group, &format!("{name} added you to a group chat")).await;
}

async fn sessions_replaced(json: &Tree) {
   if json.sort() != data::Kind::List {
      return;
   }
   let fresh = learn_devices(device_kinds(json));
   if let Some(kind) = fresh.first() {
      alert(
         Alarm::Device,
         &format!(
            "Your account just signed in on {}. If that was not you, change your password",
            device_name(kind)
         ),
      )
      .await;
   }
}

async fn ready(json: &Tree) {
   let Some(me) = app::me() else {
      return;
   };
   learn_from_ready(json, me);
   app::sleep(SETTLE_MS).await;
   learn_from_database(me).await;
}

struct SecuritySounds;

#[velacord_sdk::plugin(
   tags: Hook,
   description: "Plays a soft chime when your roles change, you get timed out, someone adds you to a group or your account signs in on a new kind of device",
   warning: "Saves the kinds of devices your account signed in on, like Windows or Android, on this PC. Nothing is sent anywhere",
   version: "1.0.4",
   author: "Velacord",
   platform: "desktop",
   enabled: false,
)]
impl Plugin for SecuritySounds {
   async fn start() -> Result<(), String> {
      define_settings();
      let all = Only::ALL;
      let mut hooks = Vec::new();
      for (hook, event) in [
         (Hook::Member, Event::GuildMemberUpdate.name()),
         (Hook::Channel, Event::ChannelCreate.name()),
         (Hook::Sessions, SESSIONS_REPLACE),
         (Hook::Ready, Event::Ready.name()),
      ] {
         match events::listen(hook, event, all) {
            Ok(subscription) => hooks.push(subscription),
            Err(err) => {
               app::note(&format!(
                  "security-sounds: {event} is not followed: {}",
                  err.name()
               ));
            },
         }
      }
      if hooks.is_empty() {
         return Err("No account events are available here".to_owned());
      }
      let known = load_known_devices();
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.devices = known;
      });
      let round = ROUND.get() + 1;
      ROUND.set(round);
      app::later(Hook::Learn, round);
      Ok(())
   }

   async fn later(tag: Hook, id: u64) {
      if tag != Hook::Learn {
         return;
      }
      let me = loop {
         if ROUND.get() != id {
            return;
         }
         if let Some(me) = app::me() {
            break me;
         }
         app::sleep(NOT_READY_RETRY_MS).await;
      };
      learn_from_database(me).await;
   }

   async fn heard(tag: Hook, payload: &Heard) {
      let json = payload;
      match tag {
         Hook::Member => member_updated(&json).await,
         Hook::Channel => channel_created(&json).await,
         Hook::Sessions => sessions_replaced(&json).await,
         Hook::Ready => ready(&json).await,
         Hook::Learn => {},
      }
   }

   async fn pressed(key: String) {
      if key == TEST {
         screen::toast("This is how Security Sounds alerts sound");
         sound(Alarm::Roles).await;
      }
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn chimes_start_softly_and_never_clip() {
      for alarm in [Alarm::Roles, Alarm::Timeout, Alarm::Group, Alarm::Device] {
         let samples = chime(alarm.notes());
         let peak = samples
            .iter()
            .map(|sample| sample.unsigned_abs())
            .max()
            .unwrap_or(0);
         assert!((8_000..28_000).contains(&peak), "{alarm:?} peaks at {peak}");
         assert!(
            samples[..40]
               .iter()
               .all(|sample| sample.unsigned_abs() < 600)
         );
         assert!(
            samples[samples.len() - 20..]
               .iter()
               .all(|sample| sample.unsigned_abs() < 200)
         );
      }
   }

   #[test]
   fn reads_discord_timestamps() {
      assert_eq!(parse_time("1970-01-01T00:01:00+00:00"), Some(60_000));
      assert_eq!(
         parse_time("2024-05-31T12:00:00.000000+02:00"),
         Some(1_717_149_600_000)
      );
      assert_eq!(parse_time("nonsense"), None);
   }

   #[test]
   fn role_sentences_read_well() {
      assert_eq!(role_text(1, 0, "Home"), "You got a new role in Home");
      assert_eq!(role_text(0, 2, "Home"), "You lost 2 roles in Home");
      assert_eq!(role_text(1, 1, "Home"), "Your roles changed in Home");
   }

   #[test]
   fn device_names_never_mention_places() {
      assert_eq!(device_name("mobile/android"), "a phone on Android");
      assert_eq!(device_name("web/"), "a browser");
   }
}
