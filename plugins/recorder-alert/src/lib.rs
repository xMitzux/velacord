use std::collections::HashSet;

use velacord_sdk::{
   Tree,
   Trouble,
   app,
   events,
   events::Heard,
   names,
   past,
   screen,
   sound,
   sound::Clip,
   tone::{
      Note,
      melody,
   },
   voice,
};

const RECORDERS: &[&str] = &[
   "craig",
   "record",
   "transcri",
   "scribe",
   "notetaker",
   "minutes",
   "otter",
   "fireflies",
   "tldv",
   "clip",
];

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Voice,
}

velacord_sdk::options! {
   sound = switch(on),
      "Play a tone",
      "Play a short tone along with the notification";

   already = switch(on),
      "Bots already in the channel",
      "Also warn when you join a voice channel where a bot is already waiting";
}

#[derive(Default)]
struct State {
   bots:   HashSet<u64>,
   people: HashSet<u64>,
}

velacord_sdk::memory! {
   STATE: State;
}

fn learn(json: &Tree) {
   let mut found = Vec::new();
   let mut collect = |state: &Tree| {
      let user = state
         .at("member")
         .and_then(|member| member.at("user"))
         .or_else(|| state.at("user"));
      if let Some(user) = user
         && let Some(id) = user.id("id")
      {
         found.push((id, user.truth("bot") == Some(true)));
      }
   };
   collect(json);
   for key in ["voice_states", "updated_voice_states"] {
      for state in json.field(key).map(|list| list.items()).unwrap_or_default() {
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
   let row = past::first(
      "SELECT json_extract(CAST(v AS TEXT), '$.bot') FROM users WHERE k = ? LIMIT 1",
      vec![format!("{user:020}")],
   )
   .await;
   let bot = row
      .text(0)
      .is_some_and(|flag| flag == "1" || flag == "true");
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
      names.push(names::person(*bot).await);
   }
   let recorder = names.iter().any(|name| {
      let lower = name.to_lowercase();
      RECORDERS.iter().any(|word| lower.contains(word))
   });
   let place = if guild.is_some() {
      names::place(channel, guild).await
   } else {
      "your call".to_owned()
   };
   let who = names.join(", ");
   let verb = if already { "is already in" } else { "joined" };
   let body = if recorder {
      format!("{who} {verb} {place}. It looks like a recording bot, so what you say may be saved")
   } else {
      format!("{who} {verb} {place}. Bots in voice can record or transcribe the call")
   };
   screen::notify(&screen::Note::new(
      if recorder {
         "A recording bot is listening"
      } else {
         "A bot is in your voice channel"
      },
      &body,
   ));
   if Options::load().sound {
      let tone = melody(
         &[
            Note::new(440.0, 160),
            Note::new(440.0, 160),
            Note::new(349.23, 260),
         ],
         0.45,
      );
      match sound::play(Clip::Bytes(tone), 60).await {
         Ok(()) | Err(Trouble::Busy) => {},
         Err(err) => app::note(&format!("recorder-alert: play: {}", err.name())),
      }
   }
}

struct RecorderAlert;

#[velacord_sdk::plugin(
   tags: Hook,
   options: Options,
   description: "Tells you when a bot joins the voice channel you are in, and says so clearly when it looks like a recording or transcription bot",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for RecorderAlert {
   async fn start() -> Result<(), String> {
      events::watch(voice::EVENTS.map(|event| (Hook::Voice, event)));
      Ok(())
   }

   async fn heard(_tag: Hook, payload: &Heard) {
      let json = payload;
      learn(&json);
      let Some(me) = app::me() else {
         return;
      };
      for change in voice::handle(&payload.name, &json) {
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
