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

pub async fn fetch(path: &str, subject: &str) -> Result<Value, String> {
   let response = get(path.to_owned()).await.map_err(|err| {
      write(Level::Warn, &format!("request {path} failed: {err:?}"));
      match err {
         RequestError::NoSessionYet => "Discord is still starting. Try again in a moment.".to_owned(),
         RequestError::Network => "Discord could not be reached. Try again later.".to_owned(),
         RequestError::BadPath => format!("Couldn't load {subject}"),
      }
   })?;
   match response.status {
      200 => {
         Value::parse(&response.body).ok_or_else(|| {
            write(Level::Warn, &format!("request {path}: unreadable answer"));
            format!("Couldn't read {subject}")
         })
      },
      status => {
         write(Level::Warn, &format!("request {path} answered {status}"));
         Err(match status {
            401 | 403 => format!("You don't have access to {subject}"),
            404 => format!("Discord couldn't find {subject}"),
            429 => "Discord asked to slow down. Try again in a few seconds.".to_owned(),
            _ => format!("Couldn't load {subject} right now"),
         })
      },
   }
}
