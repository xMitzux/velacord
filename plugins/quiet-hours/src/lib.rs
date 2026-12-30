use std::collections::HashSet;

use velacord_sdk::{
   Hold,
   Tree,
   app,
   clock::Moment,
   data::mark,
   events,
   events::{
      Event,
      Heard,
      Only,
   },
   screen,
};

velacord_sdk::options! {
   from = line("22:00"),
      "Quiet from",
      "When quiet time starts, in 24-hour time like 22:00";

   until = line("07:00"),
      "Quiet until",
      "When quiet time ends, in 24-hour time like 07:00";

   scope = one_of Scope {
      *All "All servers",
      Picked "Only the servers I list",
      Except "All servers except the ones I list",
   },
      "Where",
      "Which servers stay quiet";

   servers = servers,
      "Servers",
      "The servers for the list above";

   dms = switch(off),
      "Also direct messages",
      "Keep direct messages and group chats quiet too";

   mentions = switch(on),
      "Let mentions of me through",
      "Messages that mention you or reply to you still notify you";
}

struct Cached {
   from:     Option<i64>,
   until:    Option<i64>,
   scope:    Scope,
   servers:  HashSet<u64>,
   dms:      bool,
   mentions: bool,
}

impl From<Options> for Cached {
   fn from(options: Options) -> Self {
      Self {
         from:     clock_minutes(&options.from),
         until:    clock_minutes(&options.until),
         scope:    options.scope,
         servers:  options
            .servers
            .split(|letter: char| letter == ',' || letter.is_whitespace())
            .filter_map(|part| part.trim().parse().ok())
            .collect(),
         dms:      options.dms,
         mentions: options.mentions,
      }
   }
}

velacord_sdk::memory! {
   OPTIONS: Option<Cached>;
}

fn clock_minutes(text: &str) -> Option<i64> {
   let (hours, minutes) = text
      .trim()
      .split_once([':', '.'])
      .unwrap_or((text.trim(), "0"));
   let hours = hours.trim().parse::<i64>().ok()?;
   let minutes = minutes.trim().parse::<i64>().ok()?;
   ((0..24).contains(&hours) && (0..60).contains(&minutes)).then_some(hours * 60 + minutes)
}

fn minutes_now() -> i64 {
   Moment::here(app::clock()).minute_of_day()
}

fn inside(from: i64, until: i64, minute: i64) -> bool {
   if from == until {
      return false;
   }
   if from < until {
      (from..until).contains(&minute)
   } else {
      minute >= from || minute < until
   }
}

fn mentions_me(json: &Tree, me: u64) -> bool {
   let listed = json
      .list("mentions")
      .iter()
      .any(|user| user.id("id") == Some(me));
   let replied = json.id("referenced_message/author/id") == Some(me);
   listed || replied
}

fn quiet_here(options: &Cached, guild: Option<u64>) -> bool {
   match guild {
      None => options.dms,
      Some(guild) => {
         match options.scope {
            Scope::All => true,
            Scope::Picked => options.servers.contains(&guild),
            Scope::Except => !options.servers.contains(&guild),
         }
      },
   }
}

fn reload() -> bool {
   let cached = Cached::from(Options::load());
   let valid = cached.from.is_some() && cached.until.is_some();
   OPTIONS.set(Some(cached));
   valid
}

struct QuietHours;

#[velacord_sdk::plugin(
   options: Options,
   description: "Keeps servers you pick from sending you notifications during the hours you set, while messages still arrive as usual",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for QuietHours {
   async fn start() -> Result<(), String> {
      reload();
      let all = Only::ALL;
      events::listen_first(0u32, Event::MessageCreate, all).hold()?;
      Ok(())
   }

   fn passes(_tag: u32, payload: &Heard) -> bool {
      let me = app::me();
      if me.is_some() && payload.author() == me {
         return true;
      }
      let silence = OPTIONS.with_borrow(|options| {
         let Some(options) = options.as_ref() else {
            return false;
         };
         let (Some(from), Some(until)) = (options.from, options.until) else {
            return false;
         };
         if !inside(from, until, minutes_now()) || !quiet_here(options, payload.guild()) {
            return false;
         }
         !(options.mentions && me.is_some_and(|me| mentions_me(payload, me)))
      });
      if silence && let Some(message) = payload.message() {
         let _ = message.set_marks(message.marks() | mark::SILENT);
      }
      true
   }

   async fn changed(key: OptionsKey, _options: Options) {
      let valid = reload();
      if matches!(key, OptionsKey::From | OptionsKey::Until) && !valid {
         screen::toast("Use a 24-hour time like 22:00 for quiet hours");
      }
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn reads_times_and_ranges() {
      assert_eq!(clock_minutes("22:00"), Some(1320));
      assert_eq!(clock_minutes("7.30"), Some(450));
      assert_eq!(clock_minutes("24:00"), None);
      assert!(inside(1320, 420, 1400));
      assert!(inside(1320, 420, 100));
      assert!(!inside(1320, 420, 600));
      assert!(inside(540, 1020, 600));
      assert!(!inside(600, 600, 600));
   }
}
