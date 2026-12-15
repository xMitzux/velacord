mod web;

use std::cell::RefCell;

use velacord::plugin::{
   commands::{
      Command,
      CommandOption,
      CommandShape,
      Invocation,
      OptionKind,
      OptionValue,
      Outcome,
      declare_command,
   },
   types::Place,
   ui::toast,
};

use crate::web::{
   Failure,
   encode,
   field,
   get_json,
};

const LONGEST_SUMMARY: usize = 900;

#[derive(Clone, velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "language",
      title = "Wikipedia language",
      description = "The language code of the Wikipedia to search, like en, de, fr or es",
      default = "en"
   )]
   language: String,
}

thread_local! {
   static COMMAND: RefCell<Option<Command>> = const { RefCell::new(None) };
}

fn text_of(invocation: &Invocation, name: &str) -> Option<String> {
   invocation.arguments.iter().find_map(|argument| {
      match &argument.value {
         OptionValue::Text(text) if argument.name == name => Some(text.trim().to_owned()),
         _ => None,
      }
   })
}

fn shared(invocation: &Invocation) -> bool {
   invocation.arguments.iter().any(|argument| {
      argument.name == "share" && matches!(argument.value, OptionValue::Boolean(true))
   })
}

fn language(typed: Option<String>) -> String {
   let picked = typed
      .filter(|code| !code.is_empty())
      .unwrap_or_else(|| Options::load().language)
      .trim()
      .to_lowercase();
   let fine = (2..=12).contains(&picked.len()) && picked.chars().all(|letter| letter.is_ascii_lowercase() || letter == '-');
   if fine { picked } else { "en".to_owned() }
}

fn clip(text: &str, most: usize) -> String {
   let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
   if flat.chars().count() <= most {
      return flat;
   }
   let cut: String = flat.chars().take(most).collect();
   let sentence = cut.rfind(". ").map_or(cut.as_str(), |end| &cut[..=end]);
   format!("{} …", sentence.trim_end())
}

async fn best_title(query: &str, code: &str) -> Result<Option<String>, Failure> {
   let url = format!(
      "https://{code}.wikipedia.org/w/api.php?action=opensearch&limit=1&namespace=0&format=json&search={}",
      encode(query)
   );
   let json = get_json(&url).await?;
   Ok(json
      .items()
      .get(1)
      .and_then(|titles| titles.items().into_iter().next())
      .and_then(|title| title.text()))
}

async fn summary(query: &str, code: &str) -> Result<Option<String>, Failure> {
   let Some(title) = best_title(query, code).await? else {
      return Ok(None);
   };
   let url = format!(
      "https://{code}.wikipedia.org/api/rest_v1/page/summary/{}",
      encode(&title.replace(' ', "_"))
   );
   let json = get_json(&url).await?;
   let heading = field(&json, "title").unwrap_or(title);
   let Some(extract) = field(&json, "extract") else {
      return Ok(None);
   };
   let link = json
      .get("content_urls")
      .and_then(|urls| urls.get("desktop"))
      .and_then(|desktop| field(&desktop, "page"))
      .unwrap_or_else(|| format!("https://{code}.wikipedia.org/wiki/{}", encode(&heading.replace(' ', "_"))));
   let kind = field(&json, "type").unwrap_or_default();
   let mut text = format!("📚 **{heading}**\n{}", clip(&extract, LONGEST_SUMMARY));
   if kind == "disambiguation" {
      text.push_str("\nThis word has several meanings, the page lists them all.");
   }
   text.push_str(&format!("\n<{link}>"));
   Ok(Some(text))
}

struct WikiSearch;

#[velacord_sdk::plugin(
   grants: [http],
   settings: Options,
   description: "Adds /wiki, which shows a short Wikipedia summary of any topic with a link, only to you unless you share it",
   warning: "Sends the topic you look up to Wikipedia",
   version: "1.0.1",
   author: "Velacord",
)]
impl Plugin for WikiSearch {
   async fn init() -> Result<(), String> {
      let shape = CommandShape::Options(vec![
         CommandOption {
            name: "topic".to_owned(),
            description: "What to look up".to_owned(),
            kind: OptionKind::Text,
            required: true,
            max_length: Some(200),
            ..Default::default()
         },
         CommandOption {
            name: "language".to_owned(),
            description: "Language code like en, de or fr, if not the one from the settings".to_owned(),
            kind: OptionKind::Text,
            required: false,
            max_length: Some(12),
            ..Default::default()
         },
         CommandOption {
            name: "share".to_owned(),
            description: "Send the summary in chat for everyone. Off shows it only to you".to_owned(),
            kind: OptionKind::Boolean,
            required: false,
            ..Default::default()
         },
      ]);
      let command = declare_command(0, "wiki", "Look up a topic on Wikipedia", None, &shape)
         .map_err(|err| format!("no /wiki: {err:?}"))?;
      COMMAND.set(Some(command));
      Ok(())
   }

   async fn invoked(_tag: u32, invocation: Invocation, _place: Place) -> Outcome {
      let Some(topic) = text_of(&invocation, "topic").filter(|topic| !topic.is_empty()) else {
         toast("Type a topic to look up");
         return Outcome::None;
      };
      let code = language(text_of(&invocation, "language"));
      match summary(&topic, &code).await {
         Ok(Some(text)) => if shared(&invocation) { Outcome::Send(text) } else { Outcome::Reply(text) },
         Ok(None) | Err(Failure::Missing) => {
            toast("Wikipedia has no page for that");
            Outcome::None
         },
         Err(failure) => {
            toast(failure.text());
            Outcome::None
         },
      }
   }
}
