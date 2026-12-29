use velacord_sdk::{
   FromJson as _,
   Trouble,
   app,
   rest,
   screen::{
      self,
      Note,
   },
   store,
};

const SEEN: &str = "connections:";
const FIRST_CHECK_MS: u32 = 50_000;
const NOT_READY_RETRY_MS: u32 = 15_000;
const SLEEP_SLICE_MS: u32 = 60_000;
const MIN_INTERVAL_MIN: f64 = 10.0;
const MAX_INTERVAL_MIN: f64 = 240.0;
const DEFAULT_INTERVAL_MIN: f64 = 30.0;
const MAX_COOLDOWN_S: f64 = 6.0 * 3_600.0;
const MAX_CONNECTIONS: usize = 200;

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "interval",
      title = "Check every (minutes)",
      about = "How often to look at the accounts linked to your Discord, from 10 to 240",
      usual = 30.0
   )]
   interval: f64,
   #[option(
      key = "removed",
      title = "Removed connections",
      about = "Also tell you when a linked account disappears",
      usual = true
   )]
   removed:  bool,
}

#[derive(velacord_sdk::FromJson)]
struct Connection {
   #[json(name = "type")]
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

enum Missed {
   NotReady,
   Failed,
   RateLimited(f64),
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
   reason = "between ten minutes and six hours"
)]
fn next_check_ms(minutes: f64, retry_after: f64) -> u32 {
   let minutes = if minutes.is_finite() {
      minutes
   } else {
      DEFAULT_INTERVAL_MIN
   };
   let planned = minutes.clamp(MIN_INTERVAL_MIN, MAX_INTERVAL_MIN) * 60.0;
   let asked = if retry_after.is_finite() {
      retry_after.min(MAX_COOLDOWN_S)
   } else {
      0.0
   };
   (planned.max(asked) * 1_000.0).ceil() as u32
}

async fn sleep_for(mut remaining: u32) {
   while remaining > 0 {
      let step = remaining.min(SLEEP_SLICE_MS);
      app::sleep(step).await;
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

fn failed(why: &str) -> Missed {
   app::warn(&format!("connection-watch: {why}"));
   Missed::Failed
}

async fn fetch() -> Result<Vec<Connection>, Missed> {
   let response = rest::get("/users/@me/connections".to_owned())
      .await
      .map_err(|err| {
         match err {
            Trouble::NotReady => Missed::NotReady,
            err => failed(&format!("listing connections: {err:?}")),
         }
      })?;
   match response.status {
      200 => {
         Vec::<Connection>::parse(&response.body.text()).ok_or_else(|| failed("unexpected answer"))
      },
      429 => {
         let limit = response.read::<RateLimit>();
         Err(Missed::RateLimited(
            limit.map_or(0.0, |limit| limit.retry_after),
         ))
      },
      status => Err(failed(&format!("listing connections: HTTP {status}"))),
   }
}

async fn check() -> Result<(), Missed> {
   let me = app::me().ok_or(Missed::NotReady)?;
   let connections = fetch().await?;
   if app::me() != Some(me) {
      return Err(Missed::NotReady);
   }
   let key = format!("{SEEN}{me}");
   let stored = store::load::<Seen>(&key);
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
         screen::notify(
            &Note::new("A new account was linked to your Discord", &format!(
               "{}. If you didn't link it, remove it in Settings, Connections and change your password.",
               label(connection)
            )).stay());
      }
      if Options::load().removed {
         for connection in gone {
            screen::notify(&Note::new(
               "A linked account was removed from your Discord",
               &format!(
                  "{} is no longer connected. If you didn't remove it, check your account security.",
                  label(connection)
               ),
            ));
         }
      }
   }
   if let Err(err) = store::save(&key, &Seen { linked: current }) {
      app::warn(&format!("connection-watch: saving: {err:?}"));
   }
   Ok(())
}

struct ConnectionWatch;

#[velacord_sdk::plugin(
   options: Options,
   description: "Tells you when an account like Steam or Twitch gets linked to or removed from your Discord",
   warning: "Saves the names of your linked accounts on this PC to notice changes",
   version: "1.0.2",
   author: "Velacord",
)]
impl Plugin for ConnectionWatch {
   async fn start() -> Result<(), String> {
      app::later(0u32, 0);
      Ok(())
   }

   async fn later(_tag: u32, _id: u64) {
      app::sleep(FIRST_CHECK_MS).await;
      loop {
         let retry_after = match check().await {
            Err(Missed::NotReady) => {
               app::sleep(NOT_READY_RETRY_MS).await;
               continue;
            },
            Err(Missed::RateLimited(seconds)) => seconds,
            Ok(()) | Err(Missed::Failed) => 0.0,
         };
         sleep_for(next_check_ms(Options::load().interval, retry_after)).await;
      }
   }
}
