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

const SEEN: &str = "connections:";
const FIRST_CHECK_MS: u32 = 50_000;
const NOT_READY_RETRY_MS: u32 = 15_000;
const SLEEP_SLICE_MS: u64 = 60_000;
const MIN_INTERVAL_MIN: f64 = 10.0;
const MAX_INTERVAL_MIN: f64 = 240.0;
const DEFAULT_INTERVAL_MIN: f64 = 30.0;
const MAX_COOLDOWN_MS: u64 = 6 * 3_600_000;
const MAX_CONNECTIONS: usize = 200;

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "interval",
      title = "Check every (minutes)",
      description = "How often to look at the accounts linked to your Discord, from 10 to 240",
      default = 30.0
   )]
   interval: f64,
   #[setting(
      key = "removed",
      title = "Removed connections",
      description = "Also tell you when a linked account disappears",
      default = true
   )]
   removed:  bool,
}

#[derive(velacord_sdk::FromJson)]
struct Connection {
   #[json(rename = "type")]
   kind: String,
   id:   String,
   name: Option<String>,
}

#[derive(velacord_sdk::FromJson)]
struct RateLimit {
   retry_after: f64,
}

#[derive(Clone, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Known {
   kind: String,
   id:   String,
   name: String,
}

#[derive(velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Seen {
   linked: Vec<Known>,
}

enum Checked {
   Done,
   NotReady,
   RateLimited(u64),
}

fn service(kind: &str) -> String {
   let known = match kind {
      "battlenet" => "Battle.net",
      "bluesky" => "Bluesky",
      "bungie" => "Bungie.net",
      "crunchyroll" => "Crunchyroll",
      "domain" => "Domain",
      "ebay" => "eBay",
      "epicgames" => "Epic Games",
      "facebook" => "Facebook",
      "github" => "GitHub",
      "instagram" => "Instagram",
      "leagueoflegends" => "League of Legends",
      "mastodon" => "Mastodon",
      "paypal" => "PayPal",
      "playstation" | "playstation-stg" => "PlayStation Network",
      "reddit" => "Reddit",
      "riotgames" => "Riot Games",
      "roblox" => "Roblox",
      "spotify" => "Spotify",
      "skype" => "Skype",
      "steam" => "Steam",
      "tiktok" => "TikTok",
      "twitch" => "Twitch",
      "twitter" => "X",
      "xbox" => "Xbox",
      "youtube" => "YouTube",
      other => {
         let mut letters = other.chars();
         return letters.next().map_or_else(
            || "Another service".to_owned(),
            |first| first.to_uppercase().chain(letters).collect(),
         );
      },
   };
   known.to_owned()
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

fn label(known: &Known) -> String {
   if known.name.trim().is_empty() {
      service(&known.kind)
   } else {
      format!("{} ({})", service(&known.kind), known.name)
   }
}

async fn check() -> Checked {
   let Some(me) = current_user() else {
      return Checked::NotReady;
   };
   let response = match get("/users/@me/connections".to_owned()).await {
      Ok(response) => response,
      Err(RequestError::NoSessionYet) => return Checked::NotReady,
      Err(err) => {
         write(Level::Warn, &format!("connection-watch: listing connections: {err:?}"));
         return Checked::Done;
      },
   };
   if response.status == 429 {
      let cooldown = RateLimit::parse(&response.body).map_or(0, |limit| cooldown_ms(limit.retry_after));
      return Checked::RateLimited(cooldown);
   }
   if response.status != 200 {
      write(Level::Warn, &format!("connection-watch: listing connections: HTTP {}", response.status));
      return Checked::Done;
   }
   let Some(connections) = Vec::<Connection>::parse(&response.body) else {
      write(Level::Warn, "connection-watch: unexpected answer");
      return Checked::Done;
   };
   if current_user() != Some(me) {
      return Checked::NotReady;
   }
   let key = format!("{SEEN}{me}");
   let stored = storage::get(&key).and_then(|text| Seen::parse(&text));
   let current = connections
      .into_iter()
      .map(|connection| {
         Known {
            kind: connection.kind,
            id:   connection.id,
            name: connection.name.unwrap_or_default(),
         }
      })
      .take(MAX_CONNECTIONS)
      .collect::<Vec<_>>();
   if let Some(stored) = &stored {
      let same = |a: &Known, b: &Known| a.kind == b.kind && a.id == b.id;
      let added = current
         .iter()
         .filter(|now| !stored.linked.iter().any(|before| same(before, now)))
         .collect::<Vec<_>>();
      let gone = stored
         .linked
         .iter()
         .filter(|before| !current.iter().any(|now| same(before, now)))
         .collect::<Vec<_>>();
      for connection in added {
         notify(
            "A new account was linked to your Discord",
            Some(&format!(
               "{}. If you didn't link it, remove it in Settings, Connections and change your password.",
               label(connection)
            )),
            true,
         );
      }
      if Options::load().removed {
         for connection in gone {
            notify(
               "A linked account was removed from your Discord",
               Some(&format!(
                  "{} is no longer connected. If you didn't remove it, check your account security.",
                  label(connection)
               )),
               false,
            );
         }
      }
   }
   if let Err(err) = storage::set(&key, &Seen { linked: current }.to_json()) {
      write(Level::Warn, &format!("connection-watch: saving: {err:?}"));
   }
   Checked::Done
}

struct ConnectionWatch;

#[velacord_sdk::plugin(
   grants: [discord_read],
   settings: Options,
   description: "Tells you when an account like Steam or Twitch gets linked to or removed from your Discord",
   warning: "Saves the names of your linked accounts on this PC to notice changes",
   version: "1.0.1",
   author: "Velacord",
)]
impl Plugin for ConnectionWatch {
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
