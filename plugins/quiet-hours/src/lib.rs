use std::{
   cell::RefCell,
   collections::HashSet,
};

use exports::velacord::plugin::rewrite_handler::Verdict;
use velacord::plugin::{
   entities::MessageFlags,
   gateway::{
      Filter,
      Payload,
      Subscription,
   },
   host::{
      current_user,
      local_offset,
      now,
   },
   json::Value,
   rewrite::intercept,
   ui::toast,
};
use velacord_sdk::Event;

const DAY_MINUTES: i64 = 24 * 60;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Choice)]
enum Scope {
   #[choice(value = "all", label = "All servers")]
   All,
   #[choice(value = "picked", label = "Only the servers I list")]
   Picked,
   #[choice(value = "except", label = "All servers except the ones I list")]
   Except,
}

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "from",
      title = "Quiet from",
      description = "When quiet time starts, in 24-hour time like 22:00",
      default = "22:00"
   )]
   from:     String,
   #[setting(
      key = "until",
      title = "Quiet until",
      description = "When quiet time ends, in 24-hour time like 07:00",
      default = "07:00"
   )]
   until:    String,
   #[setting(
      key = "scope",
      title = "Where",
      description = "Which servers stay quiet",
      default = Scope::All
   )]
   scope:    Scope,
   #[setting(
      key = "servers",
      title = "Servers",
      description = "The servers for the list above",
      default = "",
      ids = "servers"
   )]
   servers:  String,
   #[setting(
      key = "dms",
      title = "Also direct messages",
      description = "Keep direct messages and group chats quiet too",
      default = false
   )]
   dms:      bool,
   #[setting(
      key = "mentions",
      title = "Let mentions of me through",
      description = "Messages that mention you or reply to you still notify you",
      default = true
   )]
   mentions: bool,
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

thread_local! {
   static OPTIONS: RefCell<Option<Cached>> = const { RefCell::new(None) };
   static HOOK: RefCell<Option<Subscription>> = const { RefCell::new(None) };
}

fn clock_minutes(text: &str) -> Option<i64> {
   let (hours, minutes) = text.trim().split_once([':', '.']).unwrap_or((text.trim(), "0"));
   let hours = hours.trim().parse::<i64>().ok()?;
   let minutes = minutes.trim().parse::<i64>().ok()?;
   ((0..24).contains(&hours) && (0..60).contains(&minutes)).then_some(hours * 60 + minutes)
}

fn minutes_now() -> i64 {
   let at = now();
   let offset = i64::from(local_offset(at).unwrap_or(0));
   let seconds = i64::try_from(at / 1000).unwrap_or(0) + offset;
   seconds.div_euclid(60).rem_euclid(DAY_MINUTES)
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

fn mentions_me(json: &Value, me: u64) -> bool {
   let listed = json
      .get("mentions")
      .map(|list| list.items())
      .unwrap_or_default()
      .iter()
      .any(|user| user.get("id").and_then(|id| id.unsigned()) == Some(me));
   let replied = json
      .get("referenced_message")
      .and_then(|message| message.get("author"))
      .and_then(|author| author.get("id"))
      .and_then(|id| id.unsigned())
      == Some(me);
   listed || replied
}

fn quiet_here(options: &Cached, guild: Option<u64>) -> bool {
   match guild {
      None => options.dms,
      Some(guild) => match options.scope {
         Scope::All => true,
         Scope::Picked => options.servers.contains(&guild),
         Scope::Except => !options.servers.contains(&guild),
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
   grants: [rewrite],
   settings: Options,
   description: "Keeps servers you pick from sending you notifications during the hours you set, while messages still arrive as usual",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for QuietHours {
   async fn init() -> Result<(), String> {
      reload();
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      HOOK.set(Some(intercept(0, Event::MessageCreate.name(), all)?));
      Ok(())
   }

   fn rewrite(_tag: u32, payload: &Payload) -> Verdict {
      let me = current_user();
      if me.is_some() && payload.author() == me {
         return Verdict::Keep;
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
         !(options.mentions && me.is_some_and(|me| mentions_me(&payload.json(), me)))
      });
      if silence && let Some(message) = payload.message() {
         let _ = message.set_flags(message.flags() | MessageFlags::SUPPRESS_NOTIFICATIONS);
      }
      Verdict::Keep
   }

   async fn setting_changed(key: OptionsKey, _options: Options) {
      let valid = reload();
      if matches!(key, OptionsKey::From | OptionsKey::Until) && !valid {
         toast("Use a 24-hour time like 22:00 for quiet hours");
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
