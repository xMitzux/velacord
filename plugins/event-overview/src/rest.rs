#![allow(dead_code)]

use crate::velacord::plugin::{
   discord::{
      RequestError,
      get,
   },
   json::Value,
   log::{
      Level,
      write,
   },
};

pub fn explain(err: &RequestError, subject: &str) -> String {
   match err {
      RequestError::NoSessionYet => "Discord is still starting. Try again in a moment.".to_owned(),
      RequestError::Network => "Discord could not be reached. Try again later.".to_owned(),
      RequestError::BadPath => format!("Couldn't load {subject}"),
   }
}

pub fn status_text(status: u16, subject: &str) -> String {
   match status {
      401 | 403 => format!("You don't have access to {subject}"),
      404 => format!("Discord couldn't find {subject}"),
      429 => "Discord asked to slow down. Try again in a few seconds.".to_owned(),
      _ => format!("Couldn't load {subject} right now"),
   }
}

pub async fn fetch(path: &str, subject: &str) -> Result<Value, String> {
   let response = get(path.to_owned()).await.map_err(|err| {
      write(Level::Warn, &format!("request {path} failed: {err:?}"));
      explain(&err, subject)
   })?;
   if response.status != 200 {
      write(Level::Warn, &format!("request {path} answered {}", response.status));
      return Err(status_text(response.status, subject));
   }
   Value::parse(&response.body).ok_or_else(|| {
      write(Level::Warn, &format!("request {path}: unreadable answer"));
      format!("Couldn't read {subject}")
   })
}

pub fn snowflake(value: Option<Value>) -> Option<u64> {
   let value = value?;
   value
      .text()
      .and_then(|text| text.trim().parse().ok())
      .or_else(|| value.unsigned())
}

pub fn word(value: &Value, key: &str) -> Option<String> {
   value
      .get(key)?
      .text()
      .map(|text| text.trim().to_owned())
      .filter(|text| !text.is_empty())
}

pub fn encode(text: &str) -> String {
   text
      .bytes()
      .map(|byte| {
         if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            char::from(byte).to_string()
         } else {
            format!("%{byte:02X}")
         }
      })
      .collect()
}
