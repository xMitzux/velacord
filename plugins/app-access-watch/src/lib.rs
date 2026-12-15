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

const SEEN: &str = "apps:";
const FIRST_CHECK_MS: u32 = 45_000;
const NOT_READY_RETRY_MS: u32 = 15_000;
const SLEEP_SLICE_MS: u64 = 60_000;
const MIN_INTERVAL_MIN: f64 = 10.0;
const MAX_INTERVAL_MIN: f64 = 240.0;
const DEFAULT_INTERVAL_MIN: f64 = 30.0;
const MAX_COOLDOWN_MS: u64 = 6 * 3_600_000;
const MAX_APPS: usize = 500;

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "interval",
      title = "Check every (minutes)",
      description = "How often to look at the apps that can use your account, from 10 to 240",
      default = 30.0
   )]
   interval:    f64,
   #[setting(
      key = "moreAccess",
      title = "Apps that get more access",
      description = "Also tell you when an app you already allowed gets new permissions",
      default = true
   )]
   more_access: bool,
}

#[derive(velacord_sdk::FromJson)]
struct Grant {
   scopes:      Option<Vec<String>>,
   application: Option<Application>,
}

#[derive(velacord_sdk::FromJson)]
struct Application {
   id:   u64,
   name: Option<String>,
}

#[derive(velacord_sdk::FromJson)]
struct RateLimit {
   retry_after: f64,
}

#[derive(Clone, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Known {
   id:     u64,
   scopes: Vec<String>,
}

#[derive(velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Seen {
   apps: Vec<Known>,
}

enum Checked {
   Done,
   NotReady,
   RateLimited(u64),
}

const RISKY: &[&str] = &[
   "guilds.join",
   "gdm.join",
   "messages.read",
   "dm_channels.read",
   "dm_channels.messages.read",
   "relationships.read",
   "relationships.write",
   "email",
   "connections",
   "voice",
   "rpc",
   "rpc.voice.write",
   "rpc.activities.write",
   "rpc.notifications.read",
   "activities.write",
];

fn plain_scope(scope: &str) -> Option<&'static str> {
   Some(match scope {
      "identify" | "openid" => return None,
      "email" => "see your email address",
      "guilds" => "see your server list",
      "guilds.join" => "add you to servers",
      "guilds.members.read" => "read your server profiles",
      "connections" => "see your connected accounts",
      "gdm.join" => "add you to group chats",
      "messages.read" | "dm_channels.messages.read" => "read your messages",
      "dm_channels.read" => "see your DMs",
      "relationships.read" => "see your friends",
      "relationships.write" => "change your friends list",
      "activities.read" => "see your activity",
      "activities.write" | "rpc.activities.write" => "change your activity",
      "voice" | "rpc.voice.read" | "rpc.voice.write" => "use voice for you",
      "rpc" => "control your Discord app",
      "rpc.notifications.read" => "read your notifications",
      "applications.commands" => "add its commands for you",
      "bot" => "add its bot to a server",
      "webhook.incoming" => "post in a channel through a webhook",
      "role_connections.write" => "update your linked roles",
      _ => "use other parts of your account",
   })
}

fn describe(scopes: &[String]) -> String {
   let mut parts: Vec<&str> = Vec::new();
   for scope in scopes {
      if let Some(part) = plain_scope(scope)
         && !parts.contains(&part)
      {
         parts.push(part);
      }
   }
   match parts.len() {
      0 => "see who you are".to_owned(),
      1 => parts[0].to_owned(),
      count => format!("{} and {}", parts[..count - 1].join(", "), parts[count - 1]),
   }
}

fn risky(scopes: &[String]) -> bool {
   scopes.iter().any(|scope| RISKY.contains(&scope.as_str()))
}

#[expect(
   clippy::cast_possible_truncation,
   clippy::cast_sign_loss,
   reason = "clamped to 10 to 240 minutes"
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

async fn sleep_for(mut remaining: u64) {
   while remaining > 0 {
      let step = remaining.min(SLEEP_SLICE_MS);
      #[expect(clippy::cast_possible_truncation, reason = "a slice fits in u32")]
      sleep(step as u32).await;
      remaining -= step;
   }
}

fn tell(name: &str, scopes: &[String], fresh: bool) {
   let title = if fresh {
      "A new app can use your account"
   } else {
      "An app got more access to your account"
   };
   let warning = if risky(scopes) {
      " This is a lot of access."
   } else {
      ""
   };
   notify(
      title,
      Some(&format!(
         "{name} can now {}.{warning} If you didn't allow this, remove it in Settings, Authorized Apps.",
         describe(scopes)
      )),
      risky(scopes),
   );
}

async fn check() -> Checked {
   let Some(me) = current_user() else {
      return Checked::NotReady;
   };
   let response = match get("/oauth2/tokens".to_owned()).await {
      Ok(response) => response,
      Err(RequestError::NoSessionYet) => return Checked::NotReady,
      Err(err) => {
         write(Level::Warn, &format!("app-access-watch: listing apps: {err:?}"));
         return Checked::Done;
      },
   };
   if response.status == 429 {
      let cooldown = RateLimit::parse(&response.body).map_or(0, |limit| cooldown_ms(limit.retry_after));
      return Checked::RateLimited(cooldown);
   }
   if response.status != 200 {
      write(Level::Warn, &format!("app-access-watch: listing apps: HTTP {}", response.status));
      return Checked::Done;
   }
   let Some(grants) = Vec::<Grant>::parse(&response.body) else {
      write(Level::Warn, "app-access-watch: unexpected answer");
      return Checked::Done;
   };
   if current_user() != Some(me) {
      return Checked::NotReady;
   }
   let key = format!("{SEEN}{me}");
   let stored = storage::get(&key).and_then(|text| Seen::parse(&text));
   let quiet = stored.is_none();
   let known = stored.map(|seen| seen.apps).unwrap_or_default();
   let more_access = Options::load().more_access;
   let mut current = Vec::new();
   for grant in &grants {
      let Some(application) = &grant.application else {
         continue;
      };
      let mut scopes = grant.scopes.clone().unwrap_or_default();
      scopes.sort();
      scopes.dedup();
      let name = application
         .name
         .clone()
         .filter(|name| !name.trim().is_empty())
         .unwrap_or_else(|| "An app".to_owned());
      if !quiet {
         match known.iter().find(|app| app.id == application.id) {
            None => tell(&name, &scopes, true),
            Some(before) if more_access => {
               let added = scopes
                  .iter()
                  .filter(|scope| !before.scopes.contains(scope))
                  .cloned()
                  .collect::<Vec<_>>();
               if added.iter().any(|scope| plain_scope(scope).is_some()) {
                  tell(&name, &added, false);
               }
            },
            Some(_) => {},
         }
      }
      if current.iter().all(|app: &Known| app.id != application.id) {
         current.push(Known {
            id: application.id,
            scopes,
         });
      }
   }
   current.truncate(MAX_APPS);
   if let Err(err) = storage::set(&key, &Seen { apps: current }.to_json()) {
      write(Level::Warn, &format!("app-access-watch: saving: {err:?}"));
   }
   Checked::Done
}

struct AppAccessWatch;

#[velacord_sdk::plugin(
   grants: [discord_read],
   settings: Options,
   description: "Tells you when a new app gets access to your Discord account, so you notice what you didn't allow",
   version: "1.0.2",
   author: "Velacord",
   warning: "Asks Discord for your authorized apps every 30 minutes by default (you can change it) and keeps the list on this PC",
)]
impl Plugin for AppAccessWatch {
   async fn init() -> Result<(), String> {
      defer(0, 0);
      Ok(())
   }

   async fn deferred(_tag: u32, _id: u64) {
      sleep(FIRST_CHECK_MS).await;
      loop {
         match check().await {
            Checked::Done => sleep_for(interval_ms(Options::load().interval)).await,
            Checked::NotReady => sleep(NOT_READY_RETRY_MS).await,
            Checked::RateLimited(cooldown) => {
               sleep_for(cooldown.max(interval_ms(Options::load().interval))).await;
            },
         }
      }
   }
}
