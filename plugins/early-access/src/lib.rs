use std::cell::RefCell;

use exports::velacord::plugin::rewrite_handler::Verdict;
use velacord::plugin::{
   discord::{
      Endpoint,
      Interceptor,
      Method,
      Pattern,
      Request,
      Response,
      Route,
   },
   discord_write::intercept_responses,
   entities::Body,
   gateway::{
      Filter,
      Payload,
      Subscription,
   },
   json::{
      Kind,
      Value,
   },
   log::{
      Level,
      write,
   },
   rewrite::intercept,
};
use velacord_sdk::Event;

const CONTROL: i64 = 0;
const NOT_IN_ROLLOUT: i64 = -1;
const FIRST_TREATMENT: i64 = 1;

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "outsideRollout",
      title = "Also experiments you are not part of",
      description = "Switch on features Discord has not rolled out to your account at all. These break more often",
      default = false
   )]
   outside_rollout: bool,
   #[setting(
      key = "leaveAlone",
      title = "Experiments to leave alone",
      description = "Names of experiments to keep as Discord set them, separated by commas, for example 2026-05_new_chat_bar",
      default = ""
   )]
   leave_alone:     String,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Ready,
   Assignments,
}

#[derive(Default)]
struct Held {
   _ready:     Option<Subscription>,
   _responses: Option<Interceptor>,
}

thread_local! {
   static HELD: RefCell<Held> = RefCell::default();
   static OPTIONS: RefCell<Option<Options>> = const { RefCell::new(None) };
}

fn with_options<T>(read: impl FnOnce(&Options) -> T) -> T {
   OPTIONS.with_borrow_mut(|cached| read(cached.get_or_insert_with(Options::load)))
}

fn murmur3(text: &str) -> u32 {
   const C1: u32 = 0xcc9e_2d51;
   const C2: u32 = 0x1b87_3593;
   let bytes = text.as_bytes();
   let mut hash = 0u32;
   let chunks = bytes.chunks_exact(4);
   let tail = chunks.remainder();
   for chunk in chunks {
      let mut block = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
      block = block.wrapping_mul(C1).rotate_left(15).wrapping_mul(C2);
      hash ^= block;
      hash = hash.rotate_left(13).wrapping_mul(5).wrapping_add(0xe654_6b64);
   }
   if !tail.is_empty() {
      let mut block = 0u32;
      for (at, byte) in tail.iter().enumerate() {
         block |= u32::from(*byte) << (8 * at);
      }
      block = block.wrapping_mul(C1).rotate_left(15).wrapping_mul(C2);
      hash ^= block;
   }
   hash ^= u32::try_from(bytes.len()).unwrap_or(u32::MAX);
   hash ^= hash >> 16;
   hash = hash.wrapping_mul(0x85eb_ca6b);
   hash ^= hash >> 13;
   hash = hash.wrapping_mul(0xc2b2_ae35);
   hash ^ (hash >> 16)
}

fn left_alone(options: &Options) -> Vec<u64> {
   options
      .leave_alone
      .split([',', '\n', ';'])
      .map(str::trim)
      .filter(|name| !name.is_empty())
      .map(|name| name.parse::<u64>().unwrap_or_else(|_| u64::from(murmur3(name))))
      .collect()
}

fn switched(entry: &Value, options: &Options, skipped: &[u64]) -> Option<String> {
   let parts = entry.items();
   if parts.len() < 3 {
      return None;
   }
   let hash = parts[0].unsigned()?;
   if skipped.contains(&hash) {
      return None;
   }
   let bucket = parts[2].integer()?;
   let wanted = bucket == CONTROL || (options.outside_rollout && bucket == NOT_IN_ROLLOUT);
   if !wanted {
      return None;
   }
   let mut texts = parts.iter().map(Value::to_text).collect::<Vec<_>>();
   texts[2] = FIRST_TREATMENT.to_string();
   Some(format!("[{}]", texts.join(",")))
}

fn upgrade(holder: &Value, key: &str) {
   let Some(list) = holder.get(key).filter(|list| list.kind() == Kind::Array) else {
      return;
   };
   let (texts, changed) = with_options(|options| {
      let skipped = left_alone(options);
      let mut changed = 0usize;
      let texts = list
         .items()
         .iter()
         .map(|entry| {
            match switched(entry, options, &skipped) {
               Some(text) => {
                  changed += 1;
                  text
               },
               None => entry.to_text(),
            }
         })
         .collect::<Vec<_>>();
      (texts, changed)
   });
   if changed == 0 {
      return;
   }
   if holder.set(key, &format!("[{}]", texts.join(","))) {
      write(Level::Info, &format!("early-access: switched on {changed} experiments"));
   } else {
      write(Level::Warn, "early-access: could not change the experiment list");
   }
}

struct EarlyAccess;

#[velacord_sdk::plugin(
   grants: [rewrite, discord_write],
   settings: Options,
   tags: Hook,
   description: "Gives your account the new version of Discord features that are still being tested",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
   restart: true,
   warning: "Unfinished Discord features can be buggy. If something breaks, turn this off and restart Discord.",
)]
impl Plugin for EarlyAccess {
   async fn init() -> Result<(), String> {
      let ready = intercept(Hook::Ready.into(), Event::Ready.name(), Filter {
         channel: None,
         guild:   None,
         author:  None,
      })
      .map_err(|err| err.name().to_owned())?;
      let responses = intercept_responses(Hook::Assignments.into(), &Route {
         method:   Some(Method::Get),
         endpoint: Endpoint::Path(Pattern {
            prefix: "/experiments".to_owned(),
            suffix: None,
         }),
      });
      HELD.with_borrow_mut(|held| {
         held._ready = Some(ready);
         held._responses = Some(responses);
      });
      Ok(())
   }

   fn rewrite(tag: Hook, payload: &Payload) -> Verdict {
      if tag == Hook::Ready {
         upgrade(&payload.json(), "experiments");
      }
      Verdict::Keep
   }

   async fn discord_rewrite_response(tag: Hook, _request: Request, status: u16, body: &Body) -> Option<Response> {
      if tag == Hook::Assignments && (200..300).contains(&status)
         && let Some(json) = body.json()
      {
         upgrade(&json, "assignments");
      }
      None
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      OPTIONS.set(Some(options));
   }
}
