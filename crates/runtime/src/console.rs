use std::{
   collections::VecDeque,
   sync::{
      Mutex,
      atomic::{
         AtomicU32,
         Ordering,
      },
   },
};

use log::{
   Level,
   Log,
   Metadata,
   Record,
};

use crate::{
   calendar::Moment,
   markup::offset_here,
   shared::{
      held,
      unix_time,
   },
};

const KEPT: usize = 200;
const HIDDEN: &str = "[redacted]";

static LINES: Mutex<VecDeque<Line>> = Mutex::new(VecDeque::new());
static PROBLEMS: AtomicU32 = AtomicU32::new(0);
static SECRETS: Mutex<Vec<String>> = Mutex::new(Vec::new());

#[derive(Clone)]
pub struct Line {
   pub level: Level,
   pub time:  String,
   pub text:  String,
}

#[must_use]
pub fn as_url_part(text: &str) -> String {
   let mut encoded = String::with_capacity(text.len());
   for byte in text.bytes() {
      match byte {
         b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' => encoded.push(char::from(byte)),
         b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')' => {
            encoded.push(char::from(byte));
         },
         _ => encoded += &format!("%{byte:02X}"),
      }
   }
   encoded
}

pub fn redact(secrets: impl IntoIterator<Item = String>) {
   let secrets = secrets.into_iter().filter(|secret| !secret.is_empty());
   let mut hidden = secrets
      .flat_map(|secret| [as_url_part(&secret), secret])
      .collect::<Vec<_>>();
   hidden.dedup();
   *held(&SECRETS) = hidden;
}

fn without_secrets(text: String) -> String {
   held(&SECRETS).iter().fold(text, |text, secret| {
      if text.contains(secret) {
         text.replace(secret, HIDDEN)
      } else {
         text
      }
   })
}

#[must_use]
pub fn problems() -> u32 {
   PROBLEMS.load(Ordering::Relaxed)
}

#[must_use]
pub fn lines() -> Vec<Line> {
   held(&LINES).iter().rev().cloned().collect()
}

fn time_of_day() -> String {
   let now = i64::try_from(unix_time().as_secs()).unwrap_or(0);
   let Moment {
      hour,
      minute,
      second,
      ..
   } = Moment::at(now + offset_here(now));
   format!("{hour:02}:{minute:02}:{second:02}")
}

pub struct Twofold<L>(pub L);

impl<L: Log> Log for Twofold<L> {
   fn enabled(&self, metadata: &Metadata<'_>) -> bool {
      self.0.enabled(metadata)
   }

   fn flush(&self) {
      self.0.flush();
   }

   fn log(&self, record: &Record<'_>) {
      let (metadata, level) = (record.metadata(), record.level());
      if !self.enabled(metadata) {
         return;
      }
      PROBLEMS.fetch_add(u32::from(level <= Level::Warn), Ordering::Relaxed);
      let text = without_secrets(record.args().to_string());
      let mut clean = Record::builder();
      clean.metadata(metadata.clone());
      clean
         .file(record.file())
         .line(record.line())
         .module_path(record.module_path());
      self.0.log(&clean.args(format_args!("{text}")).build());

      let time = time_of_day();
      {
         let mut lines = held(&LINES);
         let extra = (lines.len() + 1).saturating_sub(KEPT);
         lines.drain(..extra);
         lines.push_back(Line { level, time, text });
      }
      if let Some(platform) = crate::platform() {
         platform.logged(record.target());
      }
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   struct Written(Mutex<Vec<String>>);

   impl Log for Written {
      fn enabled(&self, metadata: &Metadata<'_>) -> bool {
         metadata.level() <= Level::Info
      }

      fn flush(&self) {}

      fn log(&self, record: &Record<'_>) {
         let place = (record.target(), record.line());
         held(&self.0).push(format!("{} {place:?} {}", record.level(), record.args()));
      }
   }

   #[test]
   fn lines_are_kept_without_secrets() {
      let tee = Twofold(Written(Mutex::default()));
      let log = |level, text: &str| {
         let mut record = Record::builder();
         let record = record.level(level).target("t").line(Some(4));
         tee.log(&record.args(format_args!("{text}")).build());
      };
      redact(["a b".to_owned(), String::new(), "key".to_owned()]);
      let before = problems();
      log(Level::Debug, "unseen");
      log(Level::Warn, "say a b, a%20b and key");
      log(Level::Info, "fine");
      redact([]);
      assert_eq!(problems(), before + 1);
      assert_eq!(*held(&tee.0.0), [
         "WARN (\"t\", Some(4)) say [redacted], [redacted] and [redacted]",
         "INFO (\"t\", Some(4)) fine",
      ]);
      let kept = lines();
      assert_eq!(
         (kept[0].text.as_str(), kept[0].level),
         ("fine", Level::Info)
      );
      assert_eq!(kept[1].text, "say [redacted], [redacted] and [redacted]");
      assert_eq!(kept[1].time.len(), 8);
      for at in 0..2 * KEPT {
         log(Level::Info, &at.to_string());
      }
      assert_eq!(lines().len(), KEPT);
      assert_eq!(as_url_part("a/ö (1)~"), "a%2F%C3%B6%20(1)~");
   }
}
