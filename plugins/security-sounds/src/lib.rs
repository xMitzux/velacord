use std::collections::{
   BTreeSet,
   HashMap,
   HashSet,
};

use velacord_sdk::{
   Tree,
   Trouble,
   app,
   clock,
   data,
   events,
   events::{
      Event,
      Heard,
   },
   names,
   options,
   options::{
      Control,
      OptionRow,
   },
   past,
   screen,
   sound,
   sound::Clip,
   store,
   tone::{
      SAMPLE_RATE,
      wav,
   },
};

const SESSIONS_REPLACE: &str = "SESSIONS_REPLACE";
const DM_KEYS: &str = "00000000000000000000:%";
const KNOWN_DEVICES: &str = "knownDevices";
const CALM_DOWN: u32 = 3000;
const UNTIL_ACCOUNT_IS_THERE: u32 = 2000;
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
}

velacord_sdk::memory! {
   STATE: State;
   WARNED: Cell<bool>;
   ROUND: Cell<u64>;
}

fn set_up_settings() {
   options::show(&[
      OptionRow::switch(
         [
            ROLES,
            "Your roles change",
            "When you get or lose a role in a server",
         ],
         true,
      ),
      OptionRow::switch(
         [
            TIMEOUT,
            "You get timed out",
            "When a server stops you from chatting for a while",
         ],
         true,
      ),
      OptionRow::switch(
         [
            GROUPS,
            "Someone adds you to a group",
            "When another person puts you into a group chat",
         ],
         true,
      ),
      OptionRow::switch(
         [
            DEVICES,
            "A new kind of device signs in",
            "When your account is used on a device type that was not seen before, like a phone or a browser",
         ],
         true,
      ),
      OptionRow::of(
         [VOLUME, "Volume", "From 0 to 100"],
         Control::Number(f64::from(QUIET)),
      ),
      OptionRow::button([
         TEST,
         "Play test sound",
         "Plays the chime you hear when your roles change",
      ]),
   ]);
}

fn wanted(alarm: Alarm) -> bool {
   !matches!(options::read(alarm.switch()), options::Value::Switch(false))
}

#[expect(
   clippy::cast_possible_truncation,
   clippy::cast_sign_loss,
   reason = "it stays between 0 and 100"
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

fn membership_of(member: &Tree) -> Membership {
   let roles = member
      .at("roles")
      .map(|roles| roles.items().iter().filter_map(Tree::as_id).collect())
      .unwrap_or_default();
   let timeout_until = member
      .text("communication_disabled_until")
      .and_then(|until| clock::read(&until));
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

async fn server_name(guild: u64) -> String {
   let name = names::server(guild).await;
   name.unwrap_or_else(|| "a server".to_owned())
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
               let key = row.text(0)?;
               let guild = key.split(':').next()?.trim().parse::<u64>().ok()?;
               let member = row.tree(1)?;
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
            .filter_map(|row| row.id(0))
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
      let Some(guild) = guild.id("id") else {
         continue;
      };
      let mine = entries
         .items()
         .into_iter()
         .find(|member| member.id("user_id") == Some(me));
      if let Some(member) = mine {
         members.insert(guild, membership_of(&member));
      }
   }
   let groups = json
      .list("private_channels")
      .iter()
      .filter(|channel| channel.whole("type") == Some(3))
      .filter_map(|channel| channel.id("id"))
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
   let roles = |count: usize, one: &str, many: &str| {
      if count == 1 {
         one.to_owned()
      } else {
         format!("{count} {many}")
      }
   };
   if gained > 0 && lost > 0 {
      format!("Your roles changed in {server}")
   } else if lost > 0 {
      format!("You lost {} in {server}", roles(lost, "a role", "roles"))
   } else {
      format!(
         "You got {} in {server}",
         roles(gained, "a new role", "new roles")
      )
   }
}

async fn member_updated(json: &Tree) {
   let Some(me) = app::me() else {
      return;
   };
   if json.id("user/id") != Some(me) {
      return;
   }
   let Some(guild) = json.guild() else {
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
         &format!(
            "You were timed out in {server} until {}",
            clock::time(until)
         ),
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
   let Some(channel) = json.id("id") else {
      return;
   };
   if !STATE.with_borrow_mut(|state| state.groups.insert(channel)) {
      return;
   }
   let Some(me) = app::me() else {
      return;
   };
   let Some(owner) = json.id("owner_id") else {
      return;
   };
   if owner == me {
      return;
   }
   let from_payload = json
      .list("recipients")
      .iter()
      .find(|user| user.id("id") == Some(owner))
      .and_then(names::of);
   let name = match from_payload {
      Some(name) => name,
      None => names::person(owner).await,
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
   app::sleep(CALM_DOWN).await;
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
      set_up_settings();
      if !events::watch([
         (Hook::Member, Event::GuildMemberUpdate.name()),
         (Hook::Channel, Event::ChannelCreate.name()),
         (Hook::Sessions, SESSIONS_REPLACE),
         (Hook::Ready, Event::Ready.name()),
      ]) {
         return Err("No account events are available here".to_owned());
      }
      let known = load_known_devices();
      STATE.with_borrow_mut(|state| {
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
         app::sleep(UNTIL_ACCOUNT_IS_THERE).await;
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
      assert_eq!(clock::read("1970-01-01T00:01:00+00:00"), Some(60_000));
      assert_eq!(
         clock::read("2024-05-31T12:00:00.000000+02:00"),
         Some(1_717_149_600_000)
      );
      assert_eq!(clock::read("nonsense"), None);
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
