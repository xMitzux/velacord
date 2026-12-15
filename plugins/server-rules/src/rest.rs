use crate::velacord::plugin::{
   discord::{
      RequestError,
   },
   json::Value,
};

pub fn explain(err: &RequestError, subject: &str) -> String {
   match err {
      RequestError::NoSessionYet => "Discord is still starting. Try again in a moment.".to_owned(),
      RequestError::Network => "Discord could not be reached. Try again later.".to_owned(),
      RequestError::BadPath => format!("Couldn't load {subject}"),
   }
}

pub fn word(value: &Value, key: &str) -> Option<String> {
   value
      .get(key)?
      .text()
      .map(|text| text.trim().to_owned())
      .filter(|text| !text.is_empty())
}
