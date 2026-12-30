use std::time::Duration;

use phoenix_runtime::remote::{
   self,
   Done,
   Reply,
   Request,
};
use serde::Deserialize;
use serde_json::{
   Value as Json,
   json,
};

use crate::{
   client_commands,
   health,
   mana_theme,
   modal::{
      self,
      ChoiceRow,
      DialogSection,
   },
};

pub const LIST: &str = ", GET /ui, POST /ui/devtools, POST /ui/{choose,sheet}, GET /health, POST \
                        /commands, GET /themes/tokens, POST /themes/reload, GET \
                        /themes/quick-css, POST /themes/quick-css";

const WAIT_FOR_AN_ANSWER: Duration = Duration::from_secs(120);

const BAD_REQUEST: &str = "400 Bad Request";
const CONFLICT: &str = "409 Conflict";
const BAD_GATEWAY: &str = "502 Bad Gateway";
const UNAVAILABLE: &str = "503 Service Unavailable";

type Answer = Result<Reply, (&'static str, String)>;

#[derive(Default, Deserialize)]
#[serde(default)]
struct Asked {
   options:   Option<Vec<Offered>>,
   title:     Option<String>,
   text:      Option<String>,
   message:   Option<String>,
   highlight: Option<bool>,
   monospace: Option<bool>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Offered {
   Plain(String),
   Styled {
      label:  String,
      #[serde(default)]
      danger: bool,
   },
}

impl From<Offered> for ChoiceRow {
   fn from(offered: Offered) -> Self {
      let (label, danger) = match offered {
         Offered::Plain(label) => (label, false),
         Offered::Styled { label, danger } => (label, danger),
      };
      Self { label, danger }
   }
}

#[derive(Deserialize)]
struct QuickCss {
   css: String,
}

pub fn answer(request: &Request) -> Option<Reply> {
   let answer = match (request.method.as_str(), request.path.as_str()) {
      ("GET", "/") if !request.accept.contains("text/html") => return None,
      ("GET", "/" | "/ui") => Ok(dashboard()),
      ("POST", "/ui/devtools") => {
         phoenix_ui_desktop::bring_up_devtools();
         Ok(remote::answer_json(&Done::Started))
      },
      ("POST", "/ui/choose") => read_dialog(&request.body).and_then(choose),
      ("POST", "/ui/sheet") => read_dialog(&request.body).and_then(sheet),
      ("GET", "/health") => {
         Ok(remote::answer_json(&json!({
            "patches": health::snapshot().patches,
            "window_seen": modal::saw_window(),
            "modal_rendered": modal::rendered(),
         })))
      },
      ("POST", "/commands") => start_command(&request.body),
      ("GET", "/themes/tokens") => {
         let names = token_names(&request.query);
         Ok(remote::answer_json(&mana_theme::list_tokens(
            names.as_deref(),
         )))
      },
      ("POST", "/themes/reload") => reload_theme(),
      ("GET", "/themes/quick-css") => {
         Ok(remote::answer_json(
            &json!({ "quick_css": mana_theme::quick_css() }),
         ))
      },
      ("POST", "/themes/quick-css") => save_quick_css(&request.body),
      _ => return None,
   };
   Some(answer.unwrap_or_else(|(status, why)| remote::err(status, &why)))
}

fn refuse<T>(status: &'static str, why: &str) -> Result<T, (&'static str, String)> {
   Err((status, why.to_owned()))
}

fn dashboard() -> Reply {
   let page = phoenix_ui_desktop::DASHBOARD_PAGE.as_bytes().to_vec();
   ("200 OK", "text/html; charset=utf-8", page)
}

fn read_dialog(body: &[u8]) -> Result<Asked, (&'static str, String)> {
   serde_json::from_slice(body).or_else(|_| refuse(BAD_REQUEST, "the dialog request isn't JSON"))
}

fn choose(mut asked: Asked) -> Answer {
   let text = asked.message.take();
   let section = text.map(|text| DialogSection::Text { title: None, text });
   ask(
      asked,
      section,
      "a choice needs a message or options to pick",
   )
}

fn sheet(mut asked: Asked) -> Answer {
   let monospace = asked.monospace.unwrap_or_default();
   let highlight = asked.highlight.unwrap_or_default();
   let section = asked.text.take().map(|text| {
      DialogSection::Code {
         title: None,
         text,
         monospace,
         highlight,
      }
   });
   ask(asked, section, "the sheet came without text")
}

fn ask(asked: Asked, section: Option<DialogSection>, empty: &str) -> Answer {
   let options = asked.options.unwrap_or_default();
   if section.is_none() && options.is_empty() {
      return refuse(BAD_REQUEST, empty);
   }
   let options = options.into_iter().map(ChoiceRow::from).collect();
   let title = asked.title.unwrap_or_else(|| "Velacord".to_owned());
   let index = modal::ask(title, section, options, WAIT_FOR_AN_ANSWER);
   Ok(remote::answer_json(&json!({ "index": index })))
}

fn start_command(body: &[u8]) -> Answer {
   let reply = client_commands::run(&String::from_utf8_lossy(body))
      .map_err(|err| (CONFLICT, format!("{err:?}")))?;
   serde_json::from_str::<Json>(&reply).map_or_else(
      |_| refuse(BAD_GATEWAY, "the command answered with invalid JSON"),
      |reply| Ok(remote::answer_json(&reply)),
   )
}

fn token_names(query: &str) -> Option<Vec<String>> {
   let asked = remote::value_in_query(query, "names")?;
   let names = asked
      .split(',')
      .map(str::trim)
      .filter(|name| !name.is_empty());
   let names: Vec<String> = names.map(str::to_owned).collect();
   (!names.is_empty()).then_some(names)
}

fn needs_themes() -> Result<(), (&'static str, String)> {
   if mana_theme::is_supported() {
      return Ok(());
   }
   refuse(UNAVAILABLE, "this Discord can't take themes")
}

fn reload_theme() -> Answer {
   needs_themes()?;
   let active = mana_theme::read_again().map_err(|err| (BAD_REQUEST, err))?;
   Ok(remote::answer_json(&json!({
      "reloaded": active.is_some(),
      "active": active == Some(true),
   })))
}

fn save_quick_css(body: &[u8]) -> Answer {
   needs_themes()?;
   let Ok(QuickCss { css }) = serde_json::from_slice(body) else {
      return refuse(BAD_REQUEST, "send the CSS as JSON, like {\"css\": \"...\"}");
   };
   mana_theme::keep_own_css(&css).map_err(|err| (CONFLICT, err))?;
   Ok(remote::answer_json(&json!({ "saved": true })))
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn options_are_labels_or_objects() {
      let body =
         br#"{"title":null,"options":["Yes",{"label":"No","danger":true},{"label":"Later"}]}"#;
      let asked = read_dialog(body).unwrap();
      assert_eq!(asked.title, None);
      let options: Vec<ChoiceRow> = asked
         .options
         .unwrap()
         .into_iter()
         .map(ChoiceRow::from)
         .collect();
      let seen: Vec<_> = options
         .iter()
         .map(|option| (option.label.as_str(), option.danger))
         .collect();
      assert_eq!(seen, [("Yes", false), ("No", true), ("Later", false)]);
   }

   #[test]
   fn empty_dialogs_are_refused_with_a_reason() {
      let why = |answer: Answer| answer.unwrap_err();
      assert_eq!(why(read_dialog(b"[]x").and_then(choose)).0, BAD_REQUEST);
      assert_eq!(
         why(choose(Asked::default())).1,
         "a choice needs a message or options to pick"
      );
      assert_eq!(
         why(sheet(Asked::default())).1,
         "the sheet came without text"
      );
      let only_message = Asked {
         message: Some("Hi".to_owned()),
         ..Asked::default()
      };
      assert_eq!(why(sheet(only_message)).1, "the sheet came without text");
   }

   #[test]
   fn asked_token_names_come_without_gaps() {
      for (query, names) in [
         (
            "names=bg,%20text-muted%20,,link",
            Some("bg|text-muted|link"),
         ),
         ("names=%20,,", None),
         ("name=bg", None),
      ] {
         let found = token_names(query).map(|names| names.join("|"));
         assert_eq!(found.as_deref(), names, "{query}");
      }
   }
}
