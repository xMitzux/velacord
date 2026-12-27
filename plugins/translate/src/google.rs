use std::{
   cell::RefCell,
   collections::HashMap,
};

use crate::{
   FromJson,
   Language,
   Translated,
   velacord::plugin::{
      http::{
         Method,
         Request,
      },
      log::{
         Level,
         write,
      },
   },
   web::{
      ask,
      escaped,
   },
};

const TRANSLATE: &str = "https://translate-pa.googleapis.com/v1/translate?";
const LANGUAGES: &str = "https://translate-pa.googleapis.com/v1/supportedLanguages?client=gtx&display_language=en&key=";
const PUBLIC_KEY: &str = "AIzaSyDLEeFI5OtFBwYBIoK_jj5m32rZK5CkCXA";

#[derive(velacord_sdk::FromJson)]
struct TranslateAnswer {
   translation: String,
   #[json(rename = "sourceLanguage")]
   source:      Option<String>,
}

#[derive(velacord_sdk::FromJson)]
struct LanguagesAnswer {
   #[json(rename = "sourceLanguages")]
   sources: Vec<NamedLanguage>,
}

#[derive(velacord_sdk::FromJson)]
struct NamedLanguage {
   language: String,
   name:     String,
}

thread_local! {
   static NAMES: RefCell<HashMap<String, String>> = RefCell::default();
}

fn get(url: String) -> Request {
   Request {
      method: Method::Get,
      url,
      headers: Vec::new(),
      body: None,
   }
}

async fn read<T: FromJson>(url: String) -> Result<T, String> {
   let answer = ask(get(url)).await?;
   if answer.status != 200 {
      return Err(format!("Google answered {}", answer.status));
   }
   answer
      .json
      .and_then(T::from_json)
      .ok_or_else(|| "Google's answer could not be read".to_owned())
}

pub async fn translate(text: &str, target: &str) -> Result<Translated, String> {
   let query = [
      ("params.client", "gtx"),
      ("dataTypes", "TRANSLATION"),
      ("key", PUBLIC_KEY),
      ("query.sourceLanguage", "auto"),
      ("query.targetLanguage", target),
      ("query.text", text),
   ]
   .map(|(name, value)| format!("{name}={}", escaped(value)))
   .join("&");
   let answer = read::<TranslateAnswer>(format!("{TRANSLATE}{query}")).await?;
   Ok(Translated {
      text:     answer.translation,
      language: answer.source.map(|code| Language { code, name: None }),
   })
}

fn known_name(code: &str) -> Option<String> {
   let code = code.to_ascii_lowercase();
   let base = code.split('-').next().unwrap_or_default();
   NAMES.with_borrow(|names| names.get(&code).or_else(|| names.get(base)).cloned())
}

pub async fn language_name(code: &str) -> String {
   if NAMES.with_borrow(HashMap::is_empty) {
      match read::<LanguagesAnswer>(format!("{LANGUAGES}{PUBLIC_KEY}")).await {
         Ok(answer) => {
            NAMES.with_borrow_mut(|names| {
               for language in answer.sources {
                  names.insert(language.language.to_ascii_lowercase(), language.name);
               }
            });
         },
         Err(reason) => write(Level::Info, &format!("translate: no language names: {reason}")),
      }
   }
   known_name(code).unwrap_or_else(|| code.to_owned())
}
