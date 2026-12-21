use std::{
   cell::{
      Cell,
      RefCell,
   },
   collections::HashSet,
};

use velacord::plugin::{
   discord::{
      RequestError,
      get,
   },
   host::{
      current_user,
      defer,
      now,
      sleep,
   },
   log::{
      Level,
      write,
   },
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   storage,
   ui::notify,
};

const SEEN: &str = "seen:";
const NOT_READY_RETRY_MS: u32 = 15_000;
const MAX_DEVICES: usize = 200;
const MIN_INTERVAL_MIN: f64 = 5.0;
const MAX_INTERVAL_MIN: f64 = 60.0;
const DEFAULT_INTERVAL_MIN: f64 = 20.0;
const SLEEP_SLICE_MS: u64 = 60_000;
const MAX_SLEEP_MS: u64 = 3_600_000;
const MAX_COOLDOWN_MS: u64 = 86_400_000;
const LOOP: u32 = 0;
const SESSIONS: u32 = 1;
const SOON: u32 = 2;
const SETTLE_MS: u32 = 5_000;
const KNOWN_GATEWAY_LIMIT: usize = 500;

thread_local! {
   static CHECKING: Cell<bool> = const { Cell::new(false) };
   static SOON_PENDING: Cell<bool> = const { Cell::new(false) };
   static GATEWAY_SEEN: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
   static HOOK: RefCell<Option<Subscription>> = const { RefCell::new(None) };
}

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "interval",
      title = "Check every (minutes)",
      description = "How often to look for new sessions, from 5 to 60",
      default = 20.0
   )]
   interval: f64,
}

#[derive(velacord_sdk::FromJson)]
struct Sessions {
   user_sessions: Vec<Session>,
}

#[derive(velacord_sdk::FromJson)]
struct Session {
   id_hash:               String,
   client_info:           Option<ClientInfo>,
   approx_last_used_time: Option<String>,
}

#[derive(velacord_sdk::FromJson)]
struct ClientInfo {
   os:       Option<String>,
   platform: Option<String>,
   location: Option<String>,
}

#[derive(velacord_sdk::FromJson)]
struct RateLimit {
   retry_after: f64,
}

#[derive(velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Seen {
   ids:   Vec<String>,
   kinds: Option<Vec<String>>,
}

enum Checked {
   Done,
   NotReady,
   RateLimited(u64),
}

fn join_parts(parts: &[&Option<String>]) -> Option<String> {
   let parts = parts
      .iter()
      .filter_map(|part| part.as_deref())
      .filter(|part| !part.is_empty())
      .collect::<Vec<_>>();
   (!parts.is_empty()).then(|| parts.join(" · "))
}

fn kind(info: Option<&ClientInfo>) -> String {
   info
      .and_then(|client| join_parts(&[&client.os, &client.platform]))
      .unwrap_or_else(|| "Unknown device".to_owned())
}

fn describe(info: Option<&ClientInfo>) -> String {
   info
      .and_then(|client| join_parts(&[&client.os, &client.platform, &client.location]))
      .unwrap_or_else(|| "Unknown device".to_owned())
}

fn digits(bytes: &[u8]) -> Option<u64> {
   std::str::from_utf8(bytes).ok()?.parse().ok()
}

fn days_from_civil(year: u64, month: u64, day: u64) -> Option<u64> {
   let year = if month <= 2 { year.checked_sub(1)? } else { year };
   let era = year / 400;
   let year_of_era = year - era * 400;
   let shifted_month = (month + 9) % 12;
   let day_of_year = (153 * shifted_month + 2) / 5 + day - 1;
   let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
   (era * 146_097 + day_of_era).checked_sub(719_468)
}

fn iso_ms(text: &str) -> Option<u64> {
   let bytes = text.as_bytes();
   if bytes.len() < 19 || bytes[4] != b'-' || bytes[7] != b'-' || bytes[13] != b':' || bytes[16] != b':' {
      return None;
   }
   let days = days_from_civil(digits(&bytes[0..4])?, digits(&bytes[5..7])?, digits(&bytes[8..10])?)?;
   let seconds = digits(&bytes[11..13])? * 3_600 + digits(&bytes[14..16])? * 60 + digits(&bytes[17..19])?;
   Some((days * 86_400 + seconds) * 1_000)
}

fn last_active(session: Option<&Session>) -> String {
   let Some(used) = session
      .and_then(|session| session.approx_last_used_time.as_deref())
      .and_then(iso_ms)
   else {
      return String::new();
   };
   let minutes = now().saturating_sub(used) / 60_000;
   let ago = match minutes {
      0..=4 => "just now".to_owned(),
      5..=59 => format!("{minutes} minutes ago"),
      60..=119 => "1 hour ago".to_owned(),
      120..=2_879 => format!("{} hours ago", minutes / 60),
      _ => format!("{} days ago", minutes / 1_440),
   };
   format!(", last active {ago}")
}

fn count_of(list: &[String], wanted: &str) -> usize {
   list.iter().filter(|item| *item == wanted).count()
}

#[expect(
   clippy::cast_possible_truncation,
   clippy::cast_sign_loss,
   reason = "clamped to 5 to 60 minutes"
)]
fn interval_ms(minutes: f64) -> u64 {
   let clamped = if minutes.is_finite() {
      minutes.clamp(MIN_INTERVAL_MIN, MAX_INTERVAL_MIN)
   } else {
      DEFAULT_INTERVAL_MIN
   };
   (clamped * 60_000.0) as u64
}

#[expect(
   clippy::cast_possible_truncation,
   clippy::cast_sign_loss,
   reason = "clamped to 0..=MAX_COOLDOWN_MS"
)]
fn cooldown_ms(retry_after: f64) -> u64 {
   if !retry_after.is_finite() || retry_after <= 0.0 {
      return 0;
   }
   (retry_after * 1000.0).ceil().min(MAX_COOLDOWN_MS as f64) as u64
}

async fn sleep_chunks(mut remaining: u64, slice: u64) {
   while remaining > 0 {
      let step = remaining.min(slice);
      #[expect(clippy::cast_possible_truncation, reason = "slice fits in u32")]
      sleep(step as u32).await;
      remaining -= step;
   }
}

async fn wait_interval() {
   let mut elapsed = 0u64;
   loop {
      let target = interval_ms(Options::load().interval);
      let Some(remaining) = target.checked_sub(elapsed).filter(|&left| left > 0) else {
         break;
      };
      let step = remaining.min(SLEEP_SLICE_MS);
      sleep(step as u32).await;
      elapsed += step;
   }
}

async fn check_once() -> Checked {
   if CHECKING.replace(true) {
      return Checked::Done;
   }
   let result = check().await;
   CHECKING.set(false);
   result
}

fn new_gateway_session(payload: &Payload) -> bool {
   let ids = payload
      .json()
      .items()
      .iter()
      .filter_map(|session| session.get("session_id").and_then(|id| id.text()))
      .collect::<Vec<_>>();
   GATEWAY_SEEN.with_borrow_mut(|seen| {
      let first = seen.is_empty();
      let mut fresh = false;
      for id in ids {
         if seen.len() >= KNOWN_GATEWAY_LIMIT {
            seen.clear();
         }
         fresh |= seen.insert(id);
      }
      fresh && !first
   })
}

async fn check() -> Checked {
   let Some(me) = current_user() else {
      return Checked::NotReady;
   };
   let response = match get("/auth/sessions".to_owned()).await {
      Ok(response) => response,
      Err(RequestError::NoSessionYet) => return Checked::NotReady,
      Err(err) => {
         write(
            Level::Warn,
            &format!("session-notifier: listing sessions: {err:?}"),
         );
         return Checked::Done;
      },
   };
   if response.status == 429 {
      let cooldown = RateLimit::parse(&response.body)
         .map_or(0, |limit| cooldown_ms(limit.retry_after));
      write(
         Level::Warn,
         "session-notifier: listing sessions: rate limited",
      );
      return Checked::RateLimited(cooldown);
   }
   if response.status != 200 {
      write(
         Level::Warn,
         &format!(
            "session-notifier: listing sessions: HTTP {}",
            response.status
         ),
      );
      return Checked::Done;
   }
   let Some(sessions) = Sessions::parse(&response.body) else {
      write(Level::Warn, "session-notifier: unexpected sessions body");
      return Checked::Done;
   };
   if sessions.user_sessions.is_empty() {
      write(Level::Warn, "session-notifier: empty sessions response");
      return Checked::Done;
   }
   if current_user() != Some(me) {
      return Checked::NotReady;
   }
   let key = format!("{SEEN}{me}");
   let stored: Option<Seen> = storage::get(&key).and_then(|text| {
      let parsed = Seen::parse(&text).filter(|seen| !seen.ids.is_empty());
      if parsed.is_none() {
         write(
            Level::Warn,
            "session-notifier: stored sessions unreadable, starting over",
         );
      }
      parsed
   });
   let known = stored.as_ref().and_then(|stored| stored.kinds.clone());
   let quiet = known.is_none();
   let mut kinds = known.unwrap_or_default();
   let mut current_kinds = Vec::new();
   for session in &sessions.user_sessions {
      current_kinds.push(kind(session.client_info.as_ref()));
   }
   let mut checked = Vec::new();
   for wanted in &current_kinds {
      if checked.contains(wanted) {
         continue;
      }
      checked.push(wanted.clone());
      let now = count_of(&current_kinds, wanted);
      let before = count_of(&kinds, wanted);
      if now <= before {
         continue;
      }
      for _ in before..now {
         kinds.push(wanted.clone());
      }
      if quiet || before > 0 {
         continue;
      }
      let used = |session: &&Session| {
         session
            .approx_last_used_time
            .as_deref()
            .and_then(iso_ms)
            .unwrap_or(0)
      };
      let of_kind = || {
         sessions
            .user_sessions
            .iter()
            .filter(|session| kind(session.client_info.as_ref()) == *wanted)
      };
      let newest = of_kind()
         .filter(|session| {
            stored
               .as_ref()
               .is_some_and(|stored| !stored.ids.contains(&session.id_hash))
         })
         .max_by_key(used)
         .or_else(|| of_kind().max_by_key(used));
      let device = describe(newest.and_then(|session| session.client_info.as_ref()));
      let active = last_active(newest);
      notify(
         "A new device signed in to your account",
         Some(&format!(
            "{device}{active}. If this wasn't you, log it out in Settings, Devices and change your password."
         )),
         true,
      );
   }
   if kinds.len() > MAX_DEVICES {
      kinds.drain(..kinds.len() - MAX_DEVICES);
   }
   let current = Seen {
      ids:     sessions
         .user_sessions
         .into_iter()
         .map(|session| session.id_hash)
         .collect(),
      kinds: Some(kinds),
   };
   if let Err(err) = storage::set(&key, &current.to_json()) {
      write(
         Level::Warn,
         &format!("session-notifier: saving sessions: {err:?}"),
      );
   }
   Checked::Done
}

struct SessionNotifier;

#[velacord_sdk::plugin(
   grants: [discord_read, gateway],
   settings: Options,
   description: "Warns you when your account signs in on a kind of device it has never used before",
   warning: "Asks Discord for your signed-in devices every 20 minutes by default and right away when Discord reports a new session, only for the account you have open. Saves their session IDs and the device kinds, without places, on this PC",
   version: "1.3.2",
   author: "Velacord",
)]
impl Plugin for SessionNotifier {
   async fn init() -> Result<(), String> {
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      match subscribe(SESSIONS, "SESSIONS_REPLACE", all) {
         Ok(hook) => HOOK.set(Some(hook)),
         Err(err) => {
            write(
               Level::Info,
               &format!("session-notifier: SESSIONS_REPLACE is not followed: {err:?}"),
            );
         },
      }
      defer(LOOP, 0);
      Ok(())
   }

   async fn gateway_event(_tag: u32, payload: &Payload) {
      if new_gateway_session(payload) && !SOON_PENDING.replace(true) {
         defer(SOON, 0);
      }
   }

   async fn deferred(tag: u32, _id: u64) {
      if tag == SOON {
         sleep(SETTLE_MS).await;
         SOON_PENDING.set(false);
         check_once().await;
         return;
      }
      loop {
         match check_once().await {
            Checked::Done => wait_interval().await,
            Checked::NotReady => sleep(NOT_READY_RETRY_MS).await,
            Checked::RateLimited(cooldown) => {
               let wait = cooldown.max(interval_ms(Options::load().interval));
               sleep_chunks(wait, MAX_SLEEP_MS).await;
            },
         }
      }
   }
}
