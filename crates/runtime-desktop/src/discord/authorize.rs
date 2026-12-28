use phoenix_runtime::{
   console::url_encoded,
   discord::{
      AUTHORIZE_TIMEOUT,
      Authorization,
      DiscordError,
   },
   fetch::Response,
};
use serde_json::Value;

use super::{
   Headers,
   send,
};
use crate::modal::{
   self,
   ChoiceOption,
   ModalSection,
};

const PATH: &str = "/oauth2/authorize";

pub fn authorize(asked: &Authorization) -> Result<String, DiscordError> {
   let path = path(asked);
   let app = send("GET", &path, Headers::new(), Vec::new())?;
   let app = text_in(&app, |answer| &answer["application"]["name"])?;
   if !agrees(&app, asked) {
      return Err(DiscordError::Declined);
   }
   let json = ("content-type".to_owned(), "application/json".to_owned());
   let agreed = br#"{"authorize":true}"#.to_vec();
   let sent_back = send("POST", &path, vec![json], agreed)?;
   text_in(&sent_back, |answer| {
      answer.get("location").unwrap_or_else(|| &answer["url"])
   })
}

fn path(asked: &Authorization) -> String {
   let query = [
      ("client_id", &asked.client_id),
      ("response_type", &asked.response_type),
      ("redirect_uri", &asked.redirect_uri),
      ("scope", &asked.scopes.join(" ")),
   ];
   let query = query.map(|(name, value)| format!("{name}={}", url_encoded(value)));
   format!("{PATH}?{}", query.join("&"))
}

fn agrees(app: &str, asked: &Authorization) -> bool {
   const AGREED: i32 = 0;
   let option = |label: &str| {
      ChoiceOption {
         label:  label.to_owned(),
         danger: false,
      }
   };
   let text = ModalSection::Text {
      title: None,
      text:  format!(
         "{app} asks for: {}. Discord sends you back to {}.",
         asked.scopes.join(", "),
         asked.redirect_uri
      ),
   };
   let options = vec![option("Authorize"), option("Cancel")];
   let title = format!("Authorize {app}?");
   modal::ask(title, Some(text), options, AUTHORIZE_TIMEOUT) == AGREED
}

fn text_in(
   response: &Response,
   find: impl FnOnce(&Value) -> &Value,
) -> Result<String, DiscordError> {
   let answer = serde_json::from_slice(&response.body).unwrap_or(Value::Null);
   let text = find(&answer).as_str().map(str::to_owned);
   text.ok_or_else(|| {
      DiscordError::Network {
         path:    PATH.to_owned(),
         message: format!("unexpected answer, status {}", response.status),
      }
   })
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn everything_asked_for_is_in_the_path() {
      let asked = Authorization {
         client_id:     "42".to_owned(),
         response_type: "code".to_owned(),
         redirect_uri:  "https://example.com/a?b".to_owned(),
         scopes:        vec!["identify".to_owned(), "guilds".to_owned()],
      };
      let expected = "/oauth2/authorize?client_id=42&response_type=code&redirect_uri=https%3A%2F%\
                      2Fexample.com%2Fa%3Fb&scope=identify%20guilds";
      assert_eq!(path(&asked), expected);
   }

   #[test]
   fn an_answer_without_the_text_is_unexpected() {
      let response = |body: &str| {
         Response {
            status:  403,
            headers: Headers::new(),
            body:    body.as_bytes().to_vec(),
         }
      };
      let name = |body: &str| text_in(&response(body), |answer| &answer["application"]["name"]);
      assert_eq!(name(r#"{"application":{"name":"App"}}"#).unwrap(), "App");
      for body in [
         "",
         "[]",
         r#"{"application":{}}"#,
         r#"{"application":{"name":1}}"#,
      ] {
         let err = name(body).unwrap_err().to_string();
         assert!(err.contains("unexpected answer, status 403"), "{err}");
      }
   }
}
