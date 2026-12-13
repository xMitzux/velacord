#![allow(dead_code)]

use crate::velacord::plugin::{
   http::{
      FetchError,
      Method,
      Request,
      fetch,
   },
   json::Value,
   log::{
      Level,
      write,
   },
};

pub enum Failure {
   Missing,
   Busy,
   Offline,
   Broken,
}

impl Failure {
   pub const fn text(&self) -> &'static str {
      match self {
         Self::Missing => "Nothing found",
         Self::Busy => "The service is busy. Try again in a moment",
         Self::Offline => "The service could not be reached. Check your connection",
         Self::Broken => "The service sent an answer that couldn't be read",
      }
   }
}

pub async fn get_json(url: &str) -> Result<Value, Failure> {
   let response = fetch(Request {
      method:  Method::Get,
      url:     url.to_owned(),
      headers: vec![
         ("Accept".to_owned(), "application/json".to_owned()),
         ("User-Agent".to_owned(), "Velacord".to_owned()),
      ],
      body:    None,
   })
   .await
   .map_err(|err| {
      let detail = match &err {
         FetchError::BadUrl => "bad url".to_owned(),
         FetchError::Timeout => "timeout".to_owned(),
         FetchError::TooLarge => "too large".to_owned(),
         FetchError::Network(reason) => reason.clone(),
      };
      write(Level::Warn, &format!("fetching {url}: {detail}"));
      Failure::Offline
   })?;
   match response.status {
      200..=299 => {},
      404 => return Err(Failure::Missing),
      429 | 503 => return Err(Failure::Busy),
      status => {
         write(Level::Warn, &format!("fetching {url}: status {status}"));
         return Err(Failure::Broken);
      },
   }
   let text = String::from_utf8_lossy(&response.body);
   Value::parse(&text).ok_or_else(|| {
      write(Level::Warn, &format!("fetching {url}: not json"));
      Failure::Broken
   })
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

pub fn field(value: &Value, key: &str) -> Option<String> {
   value
      .get(key)?
      .text()
      .map(|text| text.trim().to_owned())
      .filter(|text| !text.is_empty())
}
