use std::{
   cell::{
      Cell as Flag,
      RefCell,
   },
   collections::HashMap,
};

use velacord_sdk::{
   Tree,
   Trouble,
   app::{
      self,
      Level,
   },
   data,
   events::{
      self,
      Event,
      Heard,
      Listener,
      Only,
   },
   past::{
      self,
      Cell,
   },
   screen,
   sound::{
      self,
      Speaker,
   },
};

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Live,
   Bulk,
   Passive,
}

#[derive(Clone, velacord_sdk::Options)]
struct Options {
   #[option(key = "joins", title = "Say who joins", usual = true)]
   joins:  bool,
   #[option(key = "leaves", title = "Say who leaves", usual = true)]
   leaves: bool,
   #[option(
      key = "self",
      title = "Say when you join or leave",
      about = "Also speaks your own moves between voice channels",
      usual = false
   )]
   own:    bool,
   #[option(
      key = "volume",
      title = "Voice volume",
      about = "From 0 to 100",
      usual = 80.0
   )]
   volume: f64,
   #[option(
      key = "speed",
      title = "Speaking speed",
      about = "From -10 (slow) to 10 (fast)",
      usual = 0.0
   )]
   speed:  f64,
}

thread_local! {
   static OPTIONS: RefCell<Option<Options>> = const { RefCell::new(None) };
   static WHERE: RefCell<HashMap<u64, u64>> = RefCell::default();
   static NAMES: RefCell<HashMap<u64, String>> = RefCell::default();
   static HOOKS: RefCell<Vec<Listener>> = const { RefCell::new(Vec::new()) };
   static WARNED: Flag<bool> = const { Flag::new(false) };
}

fn options() -> Options {
   OPTIONS.with_borrow_mut(|cached| cached.get_or_insert_with(Options::load).clone())
}

#[expect(
   clippy::cast_possible_truncation,
   clippy::cast_sign_loss,
   reason = "clamped to 0..=100 first"
)]
fn volume(options: &Options) -> u8 {
   if options.volume.is_finite() {
      options.volume.clamp(0.0, 100.0).round() as u8
   } else {
      80
   }
}

#[expect(clippy::cast_possible_truncation, reason = "clamped to -10..=10 first")]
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
            remember(user, json.id("channel_id"));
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

fn cell_text(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Bytes(bytes) => String::from_utf8(bytes.clone()).ok(),
      _ => None,
   }
   .filter(|text| !text.trim().is_empty())
}

async fn name_of(user: u64) -> String {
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
         cell_text(row.first()).or_else(|| cell_text(row.get(1)))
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
   let after = json.id("channel_id");
   let mine = WHERE.with_borrow(|places| places.get(&me).copied());
   let before = remember(user, after);
   let Some(said) = change(me, mine, user, before, after) else {
      return;
   };
   let options = options();
   if !wanted(&said, &options) {
      return;
   }
   let name = name_of(user).await;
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
      let mut hooks = vec![events::listen(Hook::Live, Event::VoiceStateUpdate, all)?];
      for (hook, event) in [
         (Hook::Bulk, Event::GuildCreate),
         (Hook::Bulk, Event::ReadySupplemental),
         (Hook::Bulk, Event::CallCreate),
         (Hook::Passive, Event::PassiveUpdateV2),
      ] {
         match events::listen(hook, event, all) {
            Ok(subscription) => hooks.push(subscription),
            Err(err) => {
               app::note(&format!(
                  "voice-narrator: {} is not followed: {}",
                  event.name(),
                  err.name()
               ));
            },
         }
      }
      HOOKS.set(hooks);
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
