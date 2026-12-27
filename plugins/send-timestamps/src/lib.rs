use std::cell::RefCell;

use exports::velacord::plugin::messages_handler::Verdict;
use velacord::plugin::{
   host::{
      local_offset,
      now,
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
   ui::toast,
};

const OUTGOING: u32 = 1;
const DAY_SECONDS: i64 = 24 * 60 * 60;

thread_local! {
   static HOOK: RefCell<Option<SendHook>> = const { RefCell::new(None) };
}

struct NoTimeZone;

fn number(digits: &str) -> Option<i64> {
   if digits.bytes().all(|byte| byte.is_ascii_digit()) {
      digits.parse().ok()
   } else {
      None
   }
}

fn split_half(typed: &str) -> (&str, Option<i64>) {
   for (ending, added_hours) in [("am", 0), ("pm", 12)] {
      if let Some(clock) = typed.strip_suffix(ending) {
         return (clock.strip_suffix(' ').unwrap_or(clock), Some(added_hours));
      }
   }
   (typed, None)
}

fn seconds_after_midnight(code: &str) -> Option<i64> {
   let typed = code.to_ascii_lowercase();
   let (clock, half) = split_half(&typed);
   let (hour, minute) = clock.split_once(':')?;
   if !matches!(hour.len(), 1 | 2) || minute.len() != 2 {
      return None;
   }
   let (hour, minute) = (number(hour)?, number(minute)?);
   let hour = match half {
      None if hour < 24 => hour,
      Some(added_hours) if (1..=12).contains(&hour) => hour % 12 + added_hours,
      _ => return None,
   };
   (minute < 60).then_some((hour * 60 + minute) * 60)
}

fn offset_at(seconds: i64) -> Result<i64, NoTimeZone> {
   u64::try_from(seconds)
      .ok()
      .and_then(|seconds| local_offset(seconds * 1000))
      .map(i64::from)
      .ok_or(NoTimeZone)
}

fn next_moment(after_midnight: i64) -> Result<i64, NoTimeZone> {
   let current = i64::try_from(now() / 1000).map_err(|_| NoTimeZone)?;
   let offset = offset_at(current)?;
   let here = current + offset;
   let midnight = here - here.rem_euclid(DAY_SECONDS);
   let mut wanted = midnight + after_midnight;
   if wanted <= here {
      wanted += DAY_SECONDS;
   }
   let offset_then = offset_at(wanted - offset)?;
   Ok(wanted - offset_then)
}

fn leading_ticks(text: &str) -> usize {
   text.bytes().take_while(|byte| *byte == b'`').count()
}

fn closing_ticks(text: &str, wanted: usize) -> Option<usize> {
   let mut searched = 0;
   while let Some(found) = text[searched..].find('`') {
      let start = searched + found;
      let ticks = leading_ticks(&text[start..]);
      if ticks == wanted {
         return Some(start);
      }
      searched = start + ticks;
   }
   None
}

fn escaped_length(text: &str) -> usize {
   text.chars().take(2).map(char::len_utf8).sum()
}

fn with_timestamps(text: &str) -> Result<String, NoTimeZone> {
   let mut out = String::with_capacity(text.len());
   let mut rest = text;
   while let Some(at) = rest.find(['`', '\\']) {
      out.push_str(&rest[..at]);
      rest = &rest[at..];
      let ticks = leading_ticks(rest);
      if ticks == 0 {
         let (escaped, after) = rest.split_at(escaped_length(rest));
         out.push_str(escaped);
         rest = after;
         continue;
      }
      let Some(length) = closing_ticks(&rest[ticks..], ticks) else {
         let (lonely, after) = rest.split_at(ticks);
         out.push_str(lonely);
         rest = after;
         continue;
      };
      let (span, after) = rest.split_at(ticks + length + ticks);
      let code = &span[ticks..ticks + length];
      match seconds_after_midnight(code).filter(|_| ticks == 1) {
         Some(after_midnight) => out.push_str(&format!("<t:{}:t>", next_moment(after_midnight)?)),
         None => out.push_str(span),
      }
      rest = after;
   }
   out.push_str(rest);
   Ok(out)
}

struct SendTimestamps;

#[velacord_sdk::plugin(
   grants: [messages],
   description: "Write a time like `20:00` between backticks and everyone sees it in their own time zone",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for SendTimestamps {
   async fn init() -> Result<(), String> {
      HOOK.set(Some(hook_send(OUTGOING)));
      Ok(())
   }

   fn send(_tag: u32, text: String, _place: Place) -> Verdict {
      match with_timestamps(&text) {
         Ok(changed) if changed != text => Verdict::Replace(changed),
         Ok(_) => Verdict::Keep,
         Err(NoTimeZone) => {
            write(Level::Warn, "send-timestamps: the time zone of this device could not be read");
            toast("Couldn't read your time zone, so the time was sent as you typed it");
            Verdict::Keep
         },
      }
   }
}
