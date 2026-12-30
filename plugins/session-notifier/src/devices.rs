use velacord_sdk::{
   FromJson as _,
   clock,
};

const BETWEEN: &str = " \u{b7} ";
const UNKNOWN: &str = "Unknown device";

#[derive(Default, velacord_sdk::FromJson)]
struct Client {
   os:       Option<String>,
   platform: Option<String>,
   location: Option<String>,
}

#[derive(velacord_sdk::FromJson)]
pub struct Device {
   #[json(name = "id_hash")]
   pub id:      String,
   #[json(usual)]
   client_info: Client,
   #[json(name = "approx_last_used_time")]
   last_used:   Option<String>,
}

#[derive(velacord_sdk::FromJson)]
struct Answer {
   user_sessions: Vec<Device>,
}

fn joined(parts: &[&Option<String>]) -> String {
   parts
      .iter()
      .filter_map(|part| part.as_deref())
      .map(str::trim)
      .filter(|part| !part.is_empty())
      .collect::<Vec<_>>()
      .join(BETWEEN)
}

impl Device {
   pub fn kind(&self) -> String {
      let client = &self.client_info;
      let kind = joined(&[&client.os, &client.platform]);
      if kind.is_empty() {
         UNKNOWN.to_owned()
      } else {
         kind
      }
   }

   pub fn describe(&self, now: u64) -> String {
      let name = self.kind();
      let used = self
         .last_used
         .as_deref()
         .and_then(clock::read)
         .map(|then| format!("last active {}", ago(then, now)));
      joined(&[&Some(name), &self.client_info.location, &used])
   }
}

pub fn read(answer: &str) -> Option<Vec<Device>> {
   Answer::parse(answer).map(|answer| answer.user_sessions)
}

fn counted(count: u64, unit: &str) -> String {
   let plural = if count == 1 { "" } else { "s" };
   format!("{count} {unit}{plural} ago")
}

fn ago(then: u64, now: u64) -> String {
   let minutes = now.saturating_sub(then) / 60_000;
   match minutes {
      0..=1 => "just now".to_owned(),
      2..=59 => counted(minutes, "minute"),
      60..=1439 => counted(minutes / 60, "hour"),
      _ => counted(minutes / 1440, "day"),
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn says_how_long_ago() {
      assert_eq!(ago(0, 90_000), "just now");
      assert_eq!(ago(0, 5 * 60_000), "5 minutes ago");
      assert_eq!(ago(0, 60 * 60_000), "1 hour ago");
      assert_eq!(ago(0, 49 * 60 * 60_000), "2 days ago");
      assert_eq!(ago(60_000, 0), "just now");
   }
}
