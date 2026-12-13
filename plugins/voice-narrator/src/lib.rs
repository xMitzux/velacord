use std::{
   cell::{
      Cell as Flag,
      RefCell,
   },
   collections::HashMap,
};

use velacord::plugin::{
   audio::{
      AudioError,
      Voice,
      speak,
   },
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::current_user,
   json::{
      Kind as JsonKind,
      Value,
   },
   log::{
      Level,
      write,
   },
   stores::{
      Cell,
      sql,
   },
   ui::toast,
};
use velacord_sdk::Event;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Live,
   Bulk,
   Passive,
}

#[derive(Clone, velacord_sdk::Settings)]
struct Options {
   #[setting(key = "joins", title = "Say who joins", default = true)]
   joins:  bool,
   #[setting(key = "leaves", title = "Say who leaves", default = true)]
   leaves: bool,
   #[setting(
      key = "self",
      title = "Say when you join or leave",
      description = "Also speaks your own moves between voice channels",
      default = false
   )]
   own:    bool,
   #[setting(
      key = "volume",
      title = "Voice volume",
      description = "From 0 to 100",
      default = 80.0
   )]
   volume: f64,
   #[setting(
      key = "speed",
      title = "Speaking speed",
      description = "From -10 (slow) to 10 (fast)",
      default = 0.0
   )]
   speed:  f64,
}

thread_local! {
   static OPTIONS: RefCell<Option<Options>> = const { RefCell::new(None) };
   static WHERE: RefCell<HashMap<u64, u64>> = RefCell::default();
   static NAMES: RefCell<HashMap<u64, String>> = RefCell::default();
   static HOOKS: RefCell<Vec<Subscription>> = const { RefCell::new(Vec::new()) };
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

fn change(me: u64, mine: Option<u64>, user: u64, before: Option<u64>, after: Option<u64>) -> Option<Said> {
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

fn learn(json: &Value) {
   match json.kind() {
      JsonKind::Array => {
         for item in json.items() {
            learn(&item);
         }
      },
      JsonKind::Object => {
         if let Some(user) = json.get("user_id").and_then(|id| id.unsigned()) {
            remember(user, json.get("channel_id").and_then(|id| id.unsigned()));
            return;
         }
         for key in ["voice_states", "updated_voice_states", "guilds"] {
            if let Some(list) = json.get(key) {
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
      Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
      _ => None,
   }
   .filter(|text| !text.trim().is_empty())
}

async fn name_of(user: u64) -> String {
   if let Some(known) = NAMES.with_borrow(|names| names.get(&user).cloned()) {
      return known;
   }
   let found = match sql(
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
         write(Level::Debug, &format!("voice-narrator: name lookup: {err}"));
         None
      },
   };
   let name = found.unwrap_or_else(|| "Someone".to_owned());
   NAMES.with_borrow_mut(|names| names.insert(user, name.clone()));
   name
}

async fn say(text: &str, options: &Options) {
   let voice = Voice {
      volume: volume(options),
      rate:   rate(options),
   };
   match speak(text.to_owned(), voice).await {
      Ok(()) | Err(AudioError::Busy) => {},
      Err(err) => {
         write(Level::Warn, &format!("voice-narrator: speak: {}", err.name()));
         if !WARNED.replace(true) {
            toast("Voice Narrator can't speak on this computer");
         }
      },
   }
}

async fn live(json: &Value) {
   let Some(me) = current_user() else {
      return;
   };
   let Some(user) = json.get("user_id").and_then(|id| id.unsigned()) else {
      learn(json);
      return;
   };
   let after = json.get("channel_id").and_then(|id| id.unsigned());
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
   grants: [gateway, audio],
   settings: Options,
   description: "Speaks out who joins and leaves the voice channel you are in",
   version: "1.0.0",
   author: "Velacord",
   platform: "desktop",
   enabled: false,
)]
impl Plugin for VoiceNarrator {
   async fn init() -> Result<(), String> {
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = vec![subscribe(Hook::Live.into(), Event::VoiceStateUpdate.name(), all)?];
      for (hook, event) in [
         (Hook::Bulk, Event::GuildCreate),
         (Hook::Bulk, Event::ReadySupplemental),
         (Hook::Bulk, Event::CallCreate),
         (Hook::Passive, Event::PassiveUpdateV2),
      ] {
         match subscribe(hook.into(), event.name(), all) {
            Ok(subscription) => hooks.push(subscription),
            Err(err) => {
               write(
                  Level::Info,
                  &format!("voice-narrator: {} is not followed: {}", event.name(), err.name()),
               );
            },
         }
      }
      HOOKS.set(hooks);
      Ok(())
   }

   async fn gateway_event(tag: Hook, payload: &Payload) {
      let json = payload.json();
      match tag {
         Hook::Live => live(&json).await,
         Hook::Bulk | Hook::Passive => learn(&json),
      }
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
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
