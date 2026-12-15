use velacord::plugin::{
   discord::{
      RequestError,
      get,
   },
   host::{
      current_user,
      defer,
      sleep,
   },
   log::{
      Level,
      write,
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
   id_hash:     String,
   client_info: Option<ClientInfo>,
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
      let newest = sessions
         .user_sessions
         .iter()
         .filter(|session| kind(session.client_info.as_ref()) == *wanted)
         .find(|session| {
            stored
               .as_ref()
               .is_some_and(|stored| !stored.ids.contains(&session.id_hash))
         })
         .or_else(|| {
            sessions
               .user_sessions
               .iter()
               .find(|session| kind(session.client_info.as_ref()) == *wanted)
         });
      let device = describe(newest.and_then(|session| session.client_info.as_ref()));
      notify(
         "A new device signed in to your account",
         Some(&format!(
            "{device}. If this wasn't you, log it out in Settings, Devices and change your password."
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
   grants: [discord_read],
   settings: Options,
   description: "Warns you when your account signs in on a kind of device it has never used before",
   warning: "Asks Discord for your signed-in devices every 20 minutes by default. Saves their session IDs and the device kinds, without places, on this PC",
   version: "1.3.1",
   author: "Velacord",
)]
impl Plugin for SessionNotifier {
   async fn init() -> Result<(), String> {
      defer(0, 0);
      Ok(())
   }

   async fn deferred(_tag: u32, _id: u64) {
      loop {
         match check().await {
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
