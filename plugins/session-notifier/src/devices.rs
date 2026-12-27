use crate::{
   FromJson,
   clock,
   velacord::plugin::json::Value,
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
   #[json(rename = "id_hash")]
   pub id:    String,
   #[json(default)]
   client_info: Client,
   #[json(rename = "approx_last_used_time")]
   last_used: Option<String>,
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
      if kind.is_empty() { UNKNOWN.to_owned() } else { kind }
   }

   pub fn describe(&self, now: u64) -> String {
      let name = self.kind();
      let used = self
         .last_used
         .as_deref()
         .and_then(clock::unix_ms)
         .map(|then| format!("last active {}", clock::ago(then, now)));
      joined(&[&Some(name), &self.client_info.location, &used])
   }
}

pub fn read(answer: &str) -> Option<Vec<Device>> {
   let answer = Answer::from_json(Value::parse(answer)?)?;
   Some(answer.user_sessions)
}
