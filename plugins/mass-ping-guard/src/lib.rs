use std::cell::RefCell;

use exports::velacord::plugin::messages_handler::Verdict;
use velacord::plugin::{
   host::{
      defer,
      now,
      sleep,
   },
   log::{
      Level,
      write,
   },
   messages::{
      SendHook,
      hook_send,
   },
   types::Place,
   ui::{
      insert_composer,
      toast,
   },
};

const CONFIRM_MS: u64 = 60_000;
const RESTORE_DELAY_MS: u32 = 300;
const RESTORE: u32 = 1;

#[derive(Clone, velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "everyone",
      title = "@everyone and @here",
      description = "Ask before a message pings the whole server or everyone online",
      default = true
   )]
   everyone: bool,
   #[setting(
      key = "roles",
      title = "Role pings",
      description = "Ask before a message pings a role",
      default = true
   )]
   roles:    bool,
   #[setting(
      key = "people",
      title = "Many people at once",
      description = "Ask when a message pings at least this many people, 0 turns it off",
      default = 5.0
   )]
   people:   f64,
   #[setting(
      key = "dms",
      title = "Also in group chats",
      description = "Check group chats too, not only servers",
      default = false
   )]
   dms:      bool,
}

#[derive(Default, Debug, PartialEq, Eq)]
struct Pings {
   everyone: bool,
   here:     bool,
   roles:    usize,
   people:   usize,
}

struct Held {
   text:    String,
   channel: Option<u64>,
   at:      u64,
}

thread_local! {
   static OPTIONS: RefCell<Option<Options>> = const { RefCell::new(None) };
   static HOOK: RefCell<Option<SendHook>> = const { RefCell::new(None) };
   static HELD: RefCell<Option<Held>> = const { RefCell::new(None) };
   static RESTORING: RefCell<Option<String>> = const { RefCell::new(None) };
}

fn options() -> Options {
   OPTIONS.with_borrow_mut(|cached| cached.get_or_insert_with(Options::load).clone())
}

fn without_code(text: &str) -> String {
   let mut out = String::with_capacity(text.len());
   let mut rest = text;
   while !rest.is_empty() {
      if let Some(after) = rest.strip_prefix("```") {
         rest = after.find("```").map_or("", |end| &after[end + 3..]);
      } else if let Some(after) = rest.strip_prefix('`') {
         rest = after.find('`').map_or("", |end| &after[end + 1..]);
      } else {
         let next = rest.find('`').unwrap_or(rest.len());
         out.push_str(&rest[..next]);
         rest = &rest[next..];
      }
   }
   out
}

fn mentioned_ids(text: &str, opener: &str) -> Vec<u64> {
   let mut ids = Vec::new();
   for (at, found) in text.match_indices(opener) {
      let rest = &text[at + found.len()..];
      let Some(end) = rest.find('>') else {
         continue;
      };
      if let Ok(id) = rest[..end].parse::<u64>()
         && !ids.contains(&id)
      {
         ids.push(id);
      }
   }
   ids
}

fn count(text: &str) -> Pings {
   let plain = without_code(text);
   let mut people = mentioned_ids(&plain, "<@");
   for id in mentioned_ids(&plain, "<@!") {
      if !people.contains(&id) {
         people.push(id);
      }
   }
   Pings {
      everyone: plain.contains("@everyone"),
      here:     plain.contains("@here"),
      roles:    mentioned_ids(&plain, "<@&").len(),
      people:   people.len(),
   }
}

#[expect(
   clippy::cast_possible_truncation,
   clippy::cast_sign_loss,
   reason = "clamped to 0..=100 first"
)]
fn people_limit(options: &Options) -> usize {
   if options.people.is_finite() {
      options.people.clamp(0.0, 100.0).round() as usize
   } else {
      5
   }
}

fn reason(pings: &Pings, options: &Options) -> Option<String> {
   if options.everyone && pings.everyone {
      return Some("pings @everyone".to_owned());
   }
   if options.everyone && pings.here {
      return Some("pings @here".to_owned());
   }
   if options.roles && pings.roles == 1 {
      return Some("pings a role".to_owned());
   }
   if options.roles && pings.roles > 1 {
      return Some(format!("pings {} roles", pings.roles));
   }
   let limit = people_limit(options);
   (limit > 0 && pings.people >= limit).then(|| format!("pings {} people", pings.people))
}

fn confirmed(text: &str, channel: Option<u64>, at: u64) -> bool {
   HELD.with_borrow_mut(|held| {
      let again = held
         .as_ref()
         .is_some_and(|held| held.text == text && held.channel == channel && at.saturating_sub(held.at) <= CONFIRM_MS);
      if again {
         *held = None;
      }
      again
   })
}

struct MassPingGuard;

#[velacord_sdk::plugin(
   platform: "desktop",
   grants: [messages],
   settings: Options,
   description: "Asks once more before you send a message that pings @everyone, @here, a role or many people",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for MassPingGuard {
   async fn init() -> Result<(), String> {
      HOOK.set(Some(hook_send(0)));
      Ok(())
   }

   fn send(_tag: u32, text: String, place: Place) -> Verdict {
      let options = options();
      if place.guild.is_none() && !options.dms {
         return Verdict::Keep;
      }
      let Some(why) = reason(&count(&text), &options) else {
         return Verdict::Keep;
      };
      let at = now();
      if confirmed(&text, place.channel, at) {
         return Verdict::Keep;
      }
      HELD.set(Some(Held {
         text: text.clone(),
         channel: place.channel,
         at,
      }));
      RESTORING.set(Some(text));
      defer(RESTORE, 0);
      toast(&format!("Not sent yet: this {why}. Press Enter again to send it anyway"));
      Verdict::Drop
   }

   async fn deferred(tag: u32, _id: u64) {
      if tag != RESTORE {
         return;
      }
      sleep(RESTORE_DELAY_MS).await;
      let Some(text) = RESTORING.take() else {
         return;
      };
      if let Err(err) = insert_composer(&text) {
         write(Level::Warn, &format!("mass-ping-guard: putting the text back: {}", err.name()));
         toast("Your message was held back. Type it again to send it anyway");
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
   fn counts_pings_outside_code() {
      let pings = count("hey @everyone and <@&123> <@1> <@!2> <@1> `@here <@&9>`");
      assert_eq!(pings, Pings {
         everyone: true,
         here:     false,
         roles:    1,
         people:   2,
      });
   }

   #[test]
   fn code_blocks_do_not_ping() {
      assert_eq!(count("```\n@everyone\n```"), Pings::default());
   }
}
