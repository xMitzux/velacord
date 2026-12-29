use std::cell::RefCell;

use velacord_sdk::{
   app,
   commands::{
      self,
      Call,
      Command,
      Form,
   },
   events::{
      self,
      Event,
      Heard,
      Listener,
      Only,
   },
};

const VOICE_SERVER_UPDATE: &str = "VOICE_SERVER_UPDATE";
const DAY_MS: i64 = 86_400_000;

const AIRPORTS: &[(&str, &str)] = &[
   ("ams", "Amsterdam"),
   ("arn", "Stockholm"),
   ("atl", "Atlanta"),
   ("bom", "Mumbai"),
   ("bud", "Budapest"),
   ("cdg", "Paris"),
   ("cgk", "Jakarta"),
   ("cpt", "Cape Town"),
   ("dfw", "Dallas"),
   ("dub", "Dublin"),
   ("dus", "Düsseldorf"),
   ("dxb", "Dubai"),
   ("eze", "Buenos Aires"),
   ("fra", "Frankfurt"),
   ("gru", "São Paulo"),
   ("hel", "Helsinki"),
   ("hkg", "Hong Kong"),
   ("iad", "Washington DC"),
   ("icn", "Seoul"),
   ("jnb", "Johannesburg"),
   ("kix", "Osaka"),
   ("lax", "Los Angeles"),
   ("lhr", "London"),
   ("mad", "Madrid"),
   ("mia", "Miami"),
   ("mil", "Milan"),
   ("mxp", "Milan"),
   ("nrt", "Tokyo"),
   ("nyc", "New York"),
   ("ewr", "New York"),
   ("ord", "Chicago"),
   ("prg", "Prague"),
   ("rot", "Rotterdam"),
   ("scl", "Santiago"),
   ("sea", "Seattle"),
   ("sin", "Singapore"),
   ("sjc", "San Jose"),
   ("syd", "Sydney"),
   ("tlv", "Tel Aviv"),
   ("vie", "Vienna"),
   ("waw", "Warsaw"),
   ("yyz", "Toronto"),
   ("zrh", "Zurich"),
];

const REGION_WORDS: &[(&str, &str)] = &[
   ("rotterdam", "Rotterdam"),
   ("frankfurt", "Frankfurt"),
   ("london", "London"),
   ("madrid", "Madrid"),
   ("milan", "Milan"),
   ("stockholm", "Stockholm"),
   ("bucharest", "Bucharest"),
   ("finland", "Finland"),
   ("russia", "Russia"),
   ("india", "India"),
   ("japan", "Japan"),
   ("singapore", "Singapore"),
   ("hongkong", "Hong Kong"),
   ("sydney", "Sydney"),
   ("southafrica", "South Africa"),
   ("brazil", "Brazil"),
   ("santiago", "Santiago"),
   ("buenos-aires", "Buenos Aires"),
   ("us-east", "US East"),
   ("us-west", "US West"),
   ("us-central", "US Central"),
   ("us-south", "US South"),
   ("atlanta", "Atlanta"),
   ("newark", "Newark"),
   ("seattle", "Seattle"),
   ("santa-clara", "Santa Clara"),
   ("dubai", "Dubai"),
   ("south-korea", "South Korea"),
];

#[derive(Clone, Copy, velacord_sdk::Tag)]
enum Hook {
   Server,
   Voice,
   Command,
}

#[derive(Clone)]
struct Seen {
   host:  String,
   since: u64,
}

#[derive(Default)]
struct State {
   seen:      Option<Seen>,
   supported: bool,
   hooks:     Vec<Listener>,
   command:   Option<Command>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn host_of(endpoint: &str) -> String {
   let without_scheme = endpoint
      .trim_start_matches("wss://")
      .trim_start_matches("https://");
   without_scheme
      .split([':', '/'])
      .next()
      .unwrap_or(without_scheme)
      .to_owned()
}

fn region_of(host: &str) -> String {
   let lower = host.to_ascii_lowercase();
   if let Some((_, name)) = REGION_WORDS
      .iter()
      .find(|(word, _)| lower.starts_with(word))
   {
      return (*name).to_owned();
   }
   let first = lower.split('.').next().unwrap_or_default();
   let code_part = first.strip_prefix("c-").unwrap_or(first);
   let letters = code_part
      .chars()
      .take_while(char::is_ascii_alphabetic)
      .collect::<String>();
   if letters.len() == 3 {
      if let Some((_, name)) = AIRPORTS.iter().find(|(code, _)| *code == letters) {
         return format!("{name} ({})", letters.to_ascii_uppercase());
      }
      return letters.to_ascii_uppercase();
   }
   "Unknown".to_owned()
}

fn clock(at: u64) -> String {
   let offset = i64::from(app::utc_offset(at).unwrap_or(0)) * 1000;
   let local = i64::try_from(at).unwrap_or(i64::MAX).saturating_add(offset);
   let ms = local.rem_euclid(DAY_MS);
   format!("{:02}:{:02}", ms / 3_600_000, ms / 60_000 % 60)
}

struct VoiceServerInfo;

#[velacord_sdk::plugin(
   tags: Hook,
   description: "Shows which Discord voice server and region your call runs on with /voiceserver",
   version: "1.0.1",
   author: "Velacord",
)]
impl Plugin for VoiceServerInfo {
   async fn start() -> Result<(), String> {
      let all = || Only::ALL;
      let mut hooks = Vec::new();
      let supported = match events::listen(Hook::Server, VOICE_SERVER_UPDATE, all()) {
         Ok(subscription) => {
            hooks.push(subscription);
            true
         },
         Err(err) => {
            app::note(&format!("voice servers are not reported: {err:?}"));
            false
         },
      };
      if let Ok(subscription) = events::listen(Hook::Voice, Event::VoiceStateUpdate, all()) {
         hooks.push(subscription);
      }
      let command = commands::add(
         Hook::Command,
         "voiceserver",
         "Shows the voice server and region of your current call",
         None,
         &Form::Words,
      )
      .map_err(|_| "Couldn't add the /voiceserver command".to_owned())?;
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.supported = supported;
         state.command = Some(command);
      });
      Ok(())
   }

   async fn heard(tag: Hook, payload: &Heard) {
      let json = payload;
      match tag {
         Hook::Server => {
            let Some(endpoint) = json.text("endpoint") else {
               return;
            };
            if endpoint.is_empty() {
               return;
            }
            let host = host_of(&endpoint);
            STATE.with_borrow_mut(|state| {
               let same = state.seen.as_ref().is_some_and(|seen| seen.host == host);
               if !same {
                  state.seen = Some(Seen {
                     host,
                     since: app::clock(),
                  });
               }
            });
         },
         Hook::Voice => {
            let me = app::me();
            let user = json.id("user_id");
            if me.is_none() || user != me {
               return;
            }
            let left = json.id("channel_id").is_none();
            if left {
               STATE.with_borrow_mut(|state| state.seen = None);
            }
         },
         Hook::Command => {},
      }
   }

   async fn run(_tag: Hook, _call: Call) -> commands::Answer {
      let (supported, seen) = STATE.with_borrow(|state| (state.supported, state.seen.clone()));
      if !supported {
         return commands::Answer::Reply(
            "This Discord version doesn't share voice server details with plugins.".to_owned(),
         );
      }
      let Some(seen) = seen else {
         return commands::Answer::Reply(
            "You're not in a voice call yet. Join one and try again.".to_owned(),
         );
      };
      commands::Answer::Reply(format!(
         "Voice server: {}\nRegion: {}\nSince: {}",
         seen.host,
         region_of(&seen.host),
         clock(seen.since)
      ))
   }
}
