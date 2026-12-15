mod cache;
mod voice;

use std::{
   cell::RefCell,
   collections::HashSet,
};

use velacord::plugin::{
   audio::{
      AudioError,
      Sound,
      play,
   },
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::current_user,
   json::Value,
   log::{
      Level,
      write,
   },
   ui::notify,
};
use velacord_sdk::tone::{
   Note,
   melody,
};

const RECORDERS: &[&str] = &["craig", "record", "transcri", "scribe", "notetaker", "minutes", "otter", "fireflies", "tldv", "clip"];

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Voice,
}

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "sound",
      title = "Play a tone",
      description = "Play a short tone along with the notification",
      default = true
   )]
   sound:   bool,
   #[setting(
      key = "already",
      title = "Bots already in the channel",
      description = "Also warn when you join a voice channel where a bot is already waiting",
      default = true
   )]
   already: bool,
}

#[derive(Default)]
struct State {
   bots:   HashSet<u64>,
   people: HashSet<u64>,
   hooks:  Vec<Subscription>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn learn(json: &Value) {
   let mut found = Vec::new();
   let mut collect = |state: &Value| {
      let user = state.get("member").and_then(|member| member.get("user")).or_else(|| state.get("user"));
      if let Some(user) = user
         && let Some(id) = user.get("id").and_then(|id| id.unsigned())
      {
         found.push((id, user.get("bot").and_then(|bot| bot.boolean()) == Some(true)));
      }
   };
   collect(json);
   for key in ["voice_states", "updated_voice_states"] {
      for state in json.get(key).map(|list| list.items()).unwrap_or_default() {
         collect(&state);
      }
   }
   STATE.with_borrow_mut(|state| {
      for (id, bot) in found {
         if bot {
            state.bots.insert(id);
         } else {
            state.people.insert(id);
         }
      }
   });
}

async fn is_bot(user: u64) -> bool {
   let known = STATE.with_borrow(|state| {
      if state.bots.contains(&user) {
         Some(true)
      } else if state.people.contains(&user) {
         Some(false)
      } else {
         None
      }
   });
   if let Some(known) = known {
      return known;
   }
   let row = cache::first_row(
      "SELECT json_extract(CAST(v AS TEXT), '$.bot') FROM users WHERE k = ? LIMIT 1",
      vec![format!("{user:020}")],
   )
   .await;
   let bot = cache::cell_text(row.first()).is_some_and(|flag| flag == "1" || flag == "true");
   STATE.with_borrow_mut(|state| {
      if bot {
         state.bots.insert(user);
      } else {
         state.people.insert(user);
      }
   });
   bot
}

async fn warn(bots: &[u64], channel: u64, guild: Option<u64>, already: bool) {
   let mut names = Vec::new();
   for bot in bots.iter().take(3) {
      names.push(cache::user_name(*bot).await);
   }
   let recorder = names.iter().any(|name| {
      let lower = name.to_lowercase();
      RECORDERS.iter().any(|word| lower.contains(word))
   });
   let place = if guild.is_some() { cache::place_label(channel, guild).await } else { "your call".to_owned() };
   let who = names.join(", ");
   let verb = if already { "is already in" } else { "joined" };
   let body = if recorder {
      format!("{who} {verb} {place}. It looks like a recording bot, so what you say may be saved")
   } else {
      format!("{who} {verb} {place}. Bots in voice can record or transcribe the call")
   };
   notify(if recorder { "A recording bot is listening" } else { "A bot is in your voice channel" }, Some(&body), false);
   if Options::load().sound {
      let tone = melody(&[Note::new(440.0, 160), Note::new(440.0, 160), Note::new(349.23, 260)], 0.45);
      match play(Sound::Bytes(tone), 60).await {
         Ok(()) | Err(AudioError::Busy) => {},
         Err(err) => write(Level::Info, &format!("recorder-alert: play: {}", err.name())),
      }
   }
}

struct RecorderAlert;

#[velacord_sdk::plugin(
   tags: Hook,
   grants: [gateway, audio],
   settings: Options,
   description: "Tells you when a bot joins the voice channel you are in, and says so clearly when it looks like a recording or transcription bot",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for RecorderAlert {
   async fn init() -> Result<(), String> {
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = Vec::new();
      for event in voice::EVENTS {
         match subscribe(Hook::Voice.into(), event, all) {
            Ok(held) => hooks.push(held),
            Err(err) => write(Level::Info, &format!("recorder-alert: no {event} events: {}", err.name())),
         }
      }
      STATE.with_borrow_mut(|state| state.hooks = hooks);
      Ok(())
   }

   async fn gateway_event(_tag: Hook, payload: &Payload) {
      let json = payload.json();
      learn(&json);
      let Some(me) = current_user() else {
         return;
      };
      for change in voice::handle(&payload.event(), &json) {
         if change.seeding {
            continue;
         }
         let Some(joined) = change.joined() else {
            continue;
         };
         let guild = change.after.and_then(|after| after.guild);
         if change.user == me {
            if !Options::load().already {
               continue;
            }
            let mut bots = Vec::new();
            for (user, _) in voice::in_channel(joined) {
               if user != me && is_bot(user).await {
                  bots.push(user);
               }
            }
            if !bots.is_empty() {
               warn(&bots, joined, guild, true).await;
            }
            continue;
         }
         if voice::of(me).is_some_and(|mine| mine.channel == joined) && is_bot(change.user).await {
            warn(&[change.user], joined, guild, false).await;
         }
      }
   }
}
