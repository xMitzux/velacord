use std::collections::HashMap;

use velacord_sdk::{
   FromJson,
   app,
   coding,
   web,
};

use crate::{
   Language,
   Translated,
   web::ask,
};

const SERVICE: &str = "https://translate-pa.googleapis.com/v1";
const CLIENT: &str = "gtx";
const PUBLIC_KEY: &str = "AIzaSyDLEeFI5OtFBwYBIoK_jj5m32rZK5CkCXA";

#[derive(velacord_sdk::FromJson)]
struct TranslateAnswer {
   translation: String,
   #[json(name = "sourceLanguage")]
   source:      Option<String>,
}

#[derive(velacord_sdk::FromJson)]
struct LanguagesAnswer {
   #[json(name = "sourceLanguages")]
   sources: Vec<NamedLanguage>,
}

#[derive(velacord_sdk::FromJson)]
struct NamedLanguage {
   language: String,
   name:     String,
}

velacord_sdk::memory! {
   NAMES: HashMap<String, String>;
}

fn address(page: &str, wishes: &[(&str, &str)]) -> String {
   let mut url = format!("{SERVICE}/{page}?key={PUBLIC_KEY}");
   for (wish, value) in wishes {
      url.extend(["&", wish, "=", &coding::percent(value)]);
   }
   url
}

async fn read<T: FromJson>(url: String) -> Result<T, String> {
   let answer = ask(web::Request::get(url)).await?;
   if answer.status != 200 {
      return Err(format!("Google's answer was {}", answer.status));
   }
   answer
      .json
      .and_then(|tree| T::from_tree(&tree))
      .ok_or_else(|| "Google's answer could not be read".to_owned())
}

pub async fn translate(text: &str, target: &str) -> Result<Translated, String> {
   let url = address("translate", &[
      ("query.text", text),
      ("query.targetLanguage", target),
      ("query.sourceLanguage", "auto"),
      ("dataTypes", "TRANSLATION"),
      ("params.client", CLIENT),
   ]);
   let TranslateAnswer {
      translation,
      source,
   } = read(url).await?;
   let named = |code| Language { code, name: None };
   Ok(Translated {
      text:     translation,
      language: source.map(named),
   })
}

fn known_name(code: &str) -> Option<String> {
   let code = code.to_ascii_lowercase();
   let base = code.split('-').next().unwrap_or_default();
   NAMES.with_borrow(|names| names.get(&code).or_else(|| names.get(base)).cloned())
}

pub async fn name_of_language(code: &str) -> String {
   if NAMES.with_borrow(HashMap::is_empty) {
      let list = address("supportedLanguages", &[
         ("client", CLIENT),
         ("display_language", "en"),
      ]);
      match read::<LanguagesAnswer>(list).await {
         Ok(answer) => {
            NAMES.with_borrow_mut(|names| {
               for language in answer.sources {
                  names.insert(language.language.to_ascii_lowercase(), language.name);
               }
            });
         },
         Err(reason) => app::note(&format!("translate: no language names: {reason}")),
      }
   }
   known_name(code).unwrap_or_else(|| code.to_owned())
}
