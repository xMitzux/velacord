use std::{
   cell::{
      Cell,
      RefCell,
   },
   collections::VecDeque,
};

use velacord_sdk::{
   FromJson as _,
   Spot,
   ToJson as _,
   Verdict,
   app,
   rest::{
      self,
      Method,
   },
   screen,
   typing::{
      self,
      Moment,
   },
};

const MAX_TRIES: u32 = 4;
const MAX_WAIT_MS: f64 = 60_000.0;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Offers)]
enum Limit {
   #[offer(value = "2000", label = "2,000 characters")]
   Regular,
   #[offer(value = "4000", label = "4,000 characters (Nitro)")]
   Nitro,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Offers)]
enum Boundary {
   #[offer(value = "newlines", label = "At line breaks")]
   Lines,
   #[offer(value = "spaces", label = "Between words")]
   Words,
   #[offer(value = "characters", label = "Exactly at the limit")]
   Exact,
}

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "limit",
      title = "Message size",
      about = "The longest message you can send",
      usual = Limit::Regular
   )]
   limit:    Limit,
   #[option(
      key = "split_mode",
      title = "Where to split",
      about = "Where a long message gets cut into parts",
      usual = Boundary::Lines
   )]
   boundary: Boundary,
   #[option(
      key = "send_delay",
      title = "Pause between parts (seconds)",
      about = "How long to wait before sending the next part, from 0.5 to 10",
      usual = 1.0
   )]
   delay:    f64,
}

#[derive(velacord_sdk::ToJson)]
struct Outgoing {
   content: String,
}

#[derive(velacord_sdk::FromJson)]
struct RateLimit {
   retry_after: f64,
}

struct Job {
   channel: u64,
   parts:   Vec<String>,
}

thread_local! {
   static HOOK: RefCell<Option<typing::Watch>> = const { RefCell::new(None) };
   static QUEUE: RefCell<VecDeque<Job>> = const { RefCell::new(VecDeque::new()) };
   static RUNNING: Cell<bool> = const { Cell::new(false) };
}

const fn limit_of(limit: Limit) -> usize {
   match limit {
      Limit::Regular => 2000,
      Limit::Nitro => 4000,
   }
}

fn units(text: &str) -> usize {
   text.encode_utf16().count()
}

fn longest_prefix(text: &str, limit: usize) -> usize {
   let mut used = 0;
   for (index, character) in text.char_indices() {
      used += character.len_utf16();
      if used > limit {
         return index;
      }
   }
   text.len()
}

fn cut_at(text: &str, limit: usize, boundary: Boundary) -> usize {
   let hard = longest_prefix(text, limit);
   if hard == 0 {
      return text.chars().next().map_or(text.len(), char::len_utf8);
   }
   let head = &text[..hard];
   let line = head.rfind('\n').filter(|&at| at > 0).map(|at| at + 1);
   let word = head.rfind(' ').filter(|&at| at > 0).map(|at| at + 1);
   match boundary {
      Boundary::Lines => line.or(word).unwrap_or(hard),
      Boundary::Words => word.unwrap_or(hard),
      Boundary::Exact => hard,
   }
}

fn split(text: &str, limit: usize, boundary: Boundary) -> Vec<String> {
   let mut parts = Vec::new();
   let mut rest = text;
   while units(rest) > limit {
      let at = cut_at(rest, limit, boundary);
      parts.push(rest[..at].to_owned());
      rest = &rest[at..];
   }
   if !rest.is_empty() {
      parts.push(rest.to_owned());
   }
   parts.retain(|part| !part.trim().is_empty());
   parts
}

#[expect(
   clippy::cast_possible_truncation,
   clippy::cast_sign_loss,
   reason = "clamped to 0.5 to 10 seconds"
)]
fn pause_ms(seconds: f64) -> u32 {
   let seconds = if seconds.is_finite() {
      seconds.clamp(0.5, 10.0)
   } else {
      1.0
   };
   (seconds * 1000.0) as u32
}

#[expect(
   clippy::cast_possible_truncation,
   clippy::cast_sign_loss,
   reason = "clamped to at most one minute"
)]
fn retry_ms(body: &str) -> u32 {
   let seconds = RateLimit::parse(body).map_or(1.0, |limit| limit.retry_after);
   let seconds = if seconds.is_finite() && seconds > 0.0 {
      seconds
   } else {
      1.0
   };
   (seconds * 1000.0 + 250.0).min(MAX_WAIT_MS) as u32
}

async fn post(channel: u64, part: &str) -> bool {
   let body = Outgoing {
      content: part.to_owned(),
   }
   .to_json();
   for _ in 0..MAX_TRIES {
      let sent = rest::send(
         Method::Post,
         format!("/channels/{channel}/messages"),
         Some(body.clone()),
      )
      .await;
      match sent {
         Ok(response) if (200..300).contains(&response.status) => return true,
         Ok(response) if response.status == 429 => {
            app::sleep(retry_ms(&response.body.text())).await
         },
         _ => return false,
      }
   }
   false
}

async fn deliver(job: Job) {
   let total = job.parts.len();
   let pause = pause_ms(Options::load().delay);
   let mut sent = 0;
   for (index, part) in job.parts.iter().enumerate() {
      if index > 0 {
         app::sleep(pause).await;
      }
      if !post(job.channel, part).await {
         break;
      }
      sent += 1;
   }
   if sent == total {
      screen::toast(&format!("Sent all {total} parts"));
      return;
   }
   screen::copy(&job.parts[sent..].concat());
   screen::toast(&format!(
      "Only {sent} of {total} parts were sent. The rest is copied to your clipboard"
   ));
}

struct SplitLargeMessages;

#[velacord_sdk::plugin(
   options: Options,
   description: "Sends a too-long message as several normal messages instead of a message.txt file",
   warning: "Sends a long message as several messages in a row by itself",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for SplitLargeMessages {
   async fn start() -> Result<(), String> {
      HOOK.set(Some(typing::follow(0u32, Moment::Send)?));
      Ok(())
   }

   fn before_send(_tag: u32, text: String, place: Spot) -> Verdict {
      let Some(channel) = place.channel else {
         return Verdict::Keep;
      };
      let options = Options::load();
      let limit = limit_of(options.limit);
      if units(&text) <= limit {
         return Verdict::Keep;
      }
      let parts = split(&text, limit, options.boundary);
      if parts.len() < 2 {
         return Verdict::Keep;
      }
      screen::toast(&format!("Sending your message in {} parts", parts.len()));
      QUEUE.with_borrow_mut(|queue| queue.push_back(Job { channel, parts }));
      if !RUNNING.replace(true) {
         app::later(0u32, 0);
      }
      Verdict::Drop
   }

   async fn later(_tag: u32, _id: u64) {
      while let Some(job) = QUEUE.with_borrow_mut(VecDeque::pop_front) {
         deliver(job).await;
      }
      RUNNING.set(false);
   }
}
