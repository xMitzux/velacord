use velacord_sdk::{
   FromJson as _,
   ToJson as _,
   web,
};

use crate::{
   Language,
   Translated,
   web::{
      ask,
      escaped,
   },
};

const TRANSLATE: &str = "https://translate.kagi.com/api/translate?token=";

#[derive(Clone, Copy)]
pub enum Quality {
   Standard,
   Best,
}

pub enum Problem {
   NoToken,
   TokenRefused,
   LimitReached,
   Failed(String),
}

#[derive(velacord_sdk::ToJson)]
struct Question<'text> {
   text:            &'text str,
   source_lang:     &'static str,
   target_lang:     &'text str,
   skip_definition: bool,
   model:           &'static str,
}

#[derive(velacord_sdk::FromJson)]
struct Answer {
   translation: String,
   #[json(name = "detected_language")]
   detected:    Option<Detected>,
}

#[derive(velacord_sdk::FromJson)]
struct Detected {
   iso:   String,
   label: Option<String>,
}

fn bare_token(typed: &str) -> &str {
   let after_name = typed.trim().rsplit("token=").next().unwrap_or_default();
   after_name.split('&').next().unwrap_or_default()
}

pub async fn translate(
   text: &str,
   target: &str,
   token: &str,
   quality: Quality,
) -> Result<Translated, Problem> {
   let token = bare_token(token);
   if token.is_empty() {
      return Err(Problem::NoToken);
   }
   let question = Question {
      text,
      source_lang: "auto",
      target_lang: target,
      skip_definition: true,
      model: match quality {
         Quality::Standard => "standard",
         Quality::Best => "best",
      },
   };
   let answer = ask(web::Request {
      method:  web::Method::Post,
      url:     format!("{TRANSLATE}{}", escaped(token)),
      headers: vec![("Content-Type".to_owned(), "application/json".to_owned())],
      body:    Some(question.to_json().into_bytes()),
   })
   .await
   .map_err(|reason| Problem::Failed(format!("Kagi: {reason}")))?;
   match answer.status {
      200 => {},
      401 | 403 => return Err(Problem::TokenRefused),
      429 => return Err(Problem::LimitReached),
      other => return Err(Problem::Failed(format!("Kagi answered {other}"))),
   }
   let answer = answer
      .json
      .and_then(|tree| Answer::from_tree(&tree))
      .ok_or_else(|| Problem::Failed("Kagi's answer could not be read".to_owned()))?;
   Ok(Translated {
      text:     answer.translation,
      language: answer.detected.map(|detected| {
         Language {
            code: detected.iso,
            name: detected.label,
         }
      }),
   })
}
