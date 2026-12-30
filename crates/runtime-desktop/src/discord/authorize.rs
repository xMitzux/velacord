use phoenix_runtime::{
   console::as_url_part,
   discord::{
      AUTHORIZE_LIMIT,
      ApiFault,
      AppConsent,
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
   ChoiceRow,
   DialogSection,
};

const PATH: &str = "/oauth2/authorize";

pub fn authorize(asked: &AppConsent) -> Result<String, ApiFault> {
   let path = path(asked);
   let app = send("GET", &path, Headers::new(), Vec::new())?;
   let app = text_in(&app, |answer| &answer["application"]["name"])?;
   if !agrees(&app, asked) {
      return Err(ApiFault::Declined);
   }
   let json = ("content-type".to_owned(), "application/json".to_owned());
   let agreed = br#"{"authorize":true}"#.to_vec();
   let sent_back = send("POST", &path, vec![json], agreed)?;
   text_in(&sent_back, |answer| {
      answer.get("location").unwrap_or_else(|| &answer["url"])
   })
}

fn path(asked: &AppConsent) -> String {
   let query = [
      ("client_id", &asked.client_id),
      ("response_type", &asked.answer_type),
      ("redirect_uri", &asked.return_to),
      ("scope", &asked.scopes.join(" ")),
   ];
   let query = query.map(|(name, value)| format!("{name}={}", as_url_part(value)));
   format!("{PATH}?{}", query.join("&"))
}

fn agrees(app: &str, asked: &AppConsent) -> bool {
   const AGREED: i32 = 0;
   let option = |label: &str| {
      ChoiceRow {
         label:  label.to_owned(),
         danger: false,
      }
   };
   let text = DialogSection::Text {
      title: None,
      text:  format!(
         "{app} wants to use: {}. Afterwards Discord returns you to {}.",
         asked.scopes.join(", "),
         asked.return_to
      ),
   };
   let options = vec![option("Authorize"), option("Cancel")];
   let title = format!("Authorize {app}?");
   modal::ask(title, Some(text), options, AUTHORIZE_LIMIT) == AGREED
}

fn text_in(response: &Response, find: impl FnOnce(&Value) -> &Value) -> Result<String, ApiFault> {
   let answer = serde_json::from_slice(&response.body).unwrap_or(Value::Null);
   let text = find(&answer).as_str().map(str::to_owned);
   text.ok_or_else(|| {
      ApiFault::Network {
         path:    PATH.to_owned(),
         message: format!("Discord answered with status {}", response.status),
      }
   })
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn the_address_carries_the_whole_question() {
      let text = |text: &str| text.to_owned();
      let path = path(&AppConsent {
         scopes:      ["email", "rpc", "messages.read"].map(text).to_vec(),
         return_to:   text("http://localhost:80/?a&b"),
         answer_type: text("token"),
         client_id:   text("7203"),
      });
      let parts = [
         "/oauth2/authorize?client_id=7203",
         "response_type=token",
         "redirect_uri=http%3A%2F%2Flocalhost%3A80%2F%3Fa%26b",
         "scope=email%20rpc%20messages.read",
      ];
      assert_eq!(path, parts.join("&"));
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
         assert!(err.contains("Discord answered with status 403"), "{err}");
      }
   }
}
