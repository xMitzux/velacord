use std::collections::HashMap;

use velacord_sdk::{
   Hold,
   Tree,
   Trouble,
   app,
   app::Level,
   data,
   events,
   events::{
      Event,
      Heard,
      Only,
   },
   past,
   screen,
   sound,
   sound::Speaker,
};

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Live,
   Bulk,
   Passive,
}

velacord_sdk::options! {
   joins = switch(on),
      "Say who joins";

   leaves = switch(on),
      "Say who leaves";

   own as "self" = switch(off),
      "Say when you join or leave",
      "Also speaks your own moves between voice channels";

   volume = number(80.0),
      "Voice volume",
      "From 0 to 100";

   speed = number(0.0),
      "Speaking speed",
      "From -10 (slow) to 10 (fast)";
}

velacord_sdk::memory! {
   OPTIONS: Option<Options>;
   WHERE: HashMap<u64, u64>;
   NAMES: HashMap<u64, String>;
   WARNED: Cell<bool>;
}

fn options() -> Options {
   OPTIONS.with_borrow_mut(|cached| cached.get_or_insert_with(Options::load).clone())
}

#[expect(
   clippy::cast_possible_truncation,
   clippy::cast_sign_loss,
   reason = "it stays between 0 and 100"
)]
fn volume(options: &Options) -> u8 {
   if options.volume.is_finite() {
      options.volume.clamp(0.0, 100.0).round() as u8
   } else {
      80
   }
}

#[expect(
   clippy::cast_possible_truncation,
   reason = "it stays between -10 and 10"
)]
fn rate(options: &Options) -> i8 {
   if options.speed.is_finite() {
      options.speed.clamp(-10.0, 10.0).round() as i8
   } else {
      0
   }
}

#[derive(Debug, PartialEq, Eq)]
enum Said {
   Joined,
   Left,
   YouJoined,
   YouLeft,
}

fn change(
   me: u64,
   mine: Option<u64>,
   user: u64,
   before: Option<u64>,
   after: Option<u64>,
) -> Option<Said> {
   if before == after {
      return None;
   }
   if user == me {
      return match after {
         Some(_) => Some(Said::YouJoined),
         None => Some(Said::YouLeft),
      };
   }
   let mine = mine?;
   match (before == Some(mine), after == Some(mine)) {
      (false, true) => Some(Said::Joined),
      (true, false) => Some(Said::Left),
      _ => None,
   }
}

fn sentence(said: &Said, name: &str) -> String {
   match said {
      Said::Joined => format!("{name} joined"),
      Said::Left => format!("{name} left"),
      Said::YouJoined => "You joined the voice channel".to_owned(),
      Said::YouLeft => "You left the voice channel".to_owned(),
   }
}

fn wanted(said: &Said, options: &Options) -> bool {
   match said {
      Said::Joined => options.joins,
      Said::Left => options.leaves,
      Said::YouJoined | Said::YouLeft => options.own,
   }
}

fn remember(user: u64, channel: Option<u64>) -> Option<u64> {
   WHERE.with_borrow_mut(|places| {
      match channel {
         Some(channel) => places.insert(user, channel),
         None => places.remove(&user),
      }
   })
}

fn learn(json: &Tree) {
   match json.sort() {
      data::Kind::List => {
         for item in json.items() {
            learn(&item);
         }
      },
      data::Kind::Object => {
         if let Some(user) = json.id("user_id") {
            remember(user, json.channel());
            return;
         }
         for key in ["voice_states", "updated_voice_states", "guilds"] {
            if let Some(list) = json.field(key) {
               learn(&list);
            }
         }
      },
      _ => {},
   }
}

async fn its_name(user: u64) -> String {
   if let Some(known) = NAMES.with_borrow(|names| names.get(&user).cloned()) {
      return known;
   }
   let found = match past::ask(
      "SELECT json_extract(CAST(v AS TEXT), '$.global_name'), \
       json_extract(CAST(v AS TEXT), '$.username') FROM users WHERE k = ? LIMIT 1"
         .to_owned(),
      vec![format!("{user:020}")],
   )
   .await
   {
      Ok(rows) => {
         let row = rows.rows.into_iter().next().unwrap_or_default();
         row.text(0).or_else(|| row.text(1))
      },
      Err(err) => {
         app::log(Level::Debug, &format!("voice-narrator: name lookup: {err}"));
         None
      },
   };
   let name = found.unwrap_or_else(|| "Someone".to_owned());
   NAMES.with_borrow_mut(|names| names.insert(user, name.clone()));
   name
}

async fn say(text: &str, options: &Options) {
   let voice = Speaker {
      loud: volume(options),
      pace: rate(options),
   };
   match sound::say(text.to_owned(), voice).await {
      Ok(()) | Err(Trouble::Busy) => {},
      Err(err) => {
         app::warn(&format!("voice-narrator: speak: {}", err.name()));
         if !WARNED.replace(true) {
            screen::toast("Voice Narrator can't speak on this computer");
         }
      },
   }
}

async fn live(json: &Tree) {
   let Some(me) = app::me() else {
      return;
   };
   let Some(user) = json.id("user_id") else {
      learn(json);
      return;
   };
   let after = json.channel();
   let mine = WHERE.with_borrow(|places| places.get(&me).copied());
   let before = remember(user, after);
   let Some(said) = change(me, mine, user, before, after) else {
      return;
   };
   let options = options();
   if !wanted(&said, &options) {
      return;
   }
   let name = its_name(user).await;
   say(&sentence(&said, &name), &options).await;
}

struct VoiceNarrator;

#[velacord_sdk::plugin(
   tags: Hook,
   options: Options,
   description: "Speaks out who joins and leaves the voice channel you are in",
   version: "1.0.0",
   author: "Velacord",
   platform: "desktop",
   enabled: false,
)]
impl Plugin for VoiceNarrator {
   async fn start() -> Result<(), String> {
      let all = Only::ALL;
      events::listen(Hook::Live, Event::VoiceStateUpdate, all).hold()?;
      events::watch([
         (Hook::Bulk, Event::GuildCreate),
         (Hook::Bulk, Event::ReadySupplemental),
         (Hook::Bulk, Event::CallCreate),
         (Hook::Passive, Event::PassiveUpdateV2),
      ]);
      Ok(())
   }

   async fn heard(tag: Hook, payload: &Heard) {
      let json = payload;
      match tag {
         Hook::Live => live(&json).await,
         Hook::Bulk | Hook::Passive => learn(&json),
      }
   }

   async fn changed(_key: OptionsKey, options: Options) {
      OPTIONS.set(Some(options));
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn only_moves_into_or_out_of_your_channel_count() {
      assert_eq!(change(1, Some(10), 2, None, Some(10)), Some(Said::Joined));
      assert_eq!(change(1, Some(10), 2, Some(10), None), Some(Said::Left));
      assert_eq!(change(1, Some(10), 2, Some(10), Some(11)), Some(Said::Left));
      assert_eq!(change(1, Some(10), 2, Some(11), Some(12)), None);
      assert_eq!(change(1, None, 2, None, Some(10)), None);
      assert_eq!(change(1, Some(10), 2, Some(10), Some(10)), None);
      assert_eq!(change(1, None, 1, None, Some(10)), Some(Said::YouJoined));
      assert_eq!(change(1, Some(10), 1, Some(10), None), Some(Said::YouLeft));
   }
}
