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
   json::Value,
   log::{
      Level,
      write,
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

const DEFINE: u32 = 1;
const URBAN: u32 = 2;
const MOST_MEANINGS: usize = 3;
const MOST_DEFINITIONS: usize = 2;
const LONGEST_REPLY: usize = 1900;

thread_local! {
   static COMMANDS: RefCell<Vec<Command>> = const { RefCell::new(Vec::new()) };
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

fn options(word: &str) -> CommandShape {
   CommandShape::Options(vec![
      CommandOption {
         name: "word".to_owned(),
         description: word.to_owned(),
         kind: OptionKind::Text,
         required: true,
         max_length: Some(100),
         ..Default::default()
      },
      CommandOption {
         name: "share".to_owned(),
         description: "Send the answer in chat for everyone. Off shows it only to you".to_owned(),
         kind: OptionKind::Boolean,
         required: false,
         ..Default::default()
      },
   ])
}

fn clip(text: &str, most: usize) -> String {
   let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
   if flat.chars().count() <= most {
      return flat;
   }
   format!("{}…", flat.chars().take(most).collect::<String>().trim_end())
}

fn defined(word: &str, json: &Value) -> Option<String> {
   let entry = json.items().into_iter().next()?;
   let title = field(&entry, "word").unwrap_or_else(|| word.to_owned());
   let mut text = format!("📖 **{title}**");
   if let Some(sound) = field(&entry, "phonetic") {
      text.push_str(&format!("  {sound}"));
   }
   let mut any = false;
   for meaning in entry.get("meanings").map(|list| list.items()).unwrap_or_default().iter().take(MOST_MEANINGS) {
      let part = field(meaning, "partOfSpeech").unwrap_or_else(|| "meaning".to_owned());
      text.push_str(&format!("\n*{part}*"));
      let definitions = meaning.get("definitions").map(|list| list.items()).unwrap_or_default();
      for (index, definition) in definitions.iter().take(MOST_DEFINITIONS).enumerate() {
         let Some(said) = field(definition, "definition") else {
            continue;
         };
         any = true;
         text.push_str(&format!("\n{}. {}", index + 1, clip(&said, 300)));
         if let Some(example) = field(definition, "example") {
            text.push_str(&format!("\n   *“{}”*", clip(&example, 160)));
         }
      }
   }
   any.then(|| clip_lines(&text))
}

fn clip_lines(text: &str) -> String {
   if text.chars().count() <= LONGEST_REPLY {
      return text.to_owned();
   }
   let mut out = String::new();
   for line in text.lines() {
      if out.chars().count() + line.chars().count() + 1 > LONGEST_REPLY - 2 {
         out.push_str("\n…");
         break;
      }
      if !out.is_empty() {
         out.push('\n');
      }
      out.push_str(line);
   }
   out
}

fn unbracket(text: &str) -> String {
   text.replace(['[', ']'], "").replace("\r\n", "\n")
}

fn urban(word: &str, json: &Value) -> Option<String> {
   let list = json.get("list")?.items();
   let best = list.iter().max_by_key(|entry| {
      let up = entry.get("thumbs_up").and_then(|value| value.integer()).unwrap_or(0);
      let down = entry.get("thumbs_down").and_then(|value| value.integer()).unwrap_or(0);
      up - down
   })?;
   let title = field(best, "word").unwrap_or_else(|| word.to_owned());
   let definition = unbracket(&field(best, "definition")?);
   let mut text = format!("🏙️ **{title}** on Urban Dictionary\n{}", clip(&definition, 900));
   if let Some(example) = field(best, "example") {
      let example = unbracket(&example);
      let quoted = clip(&example, 400);
      text.push_str(&format!("\n> *{quoted}*"));
   }
   let up = best.get("thumbs_up").and_then(|value| value.integer()).unwrap_or(0);
   let down = best.get("thumbs_down").and_then(|value| value.integer()).unwrap_or(0);
   text.push_str(&format!("\n👍 {up}  👎 {down}"));
   Some(clip_lines(&text))
}

struct Dictionary;

#[velacord_sdk::plugin(
   grants: [http],
   description: "Adds /define to look up an English word and /urban for slang on Urban Dictionary, shown only to you unless you share it",
   warning: "Sends the word you look up to dictionaryapi.dev for /define or to Urban Dictionary for /urban",
   version: "1.0.1",
   author: "Velacord",
)]
impl Plugin for Dictionary {
   async fn init() -> Result<(), String> {
      let mut held = Vec::new();
      for (tag, name, description, word) in [
         (DEFINE, "define", "Look up what an English word means", "The English word to look up"),
         (URBAN, "urban", "Look up slang on Urban Dictionary", "The slang word or phrase"),
      ] {
         match declare_command(tag, name, description, None, &options(word)) {
            Ok(command) => held.push(command),
            Err(err) => write(Level::Warn, &format!("/{name} was not added: {err:?}")),
         }
      }
      if held.is_empty() {
         return Err("none of the commands could be added".to_owned());
      }
      COMMANDS.set(held);
      Ok(())
   }

   async fn invoked(tag: u32, invocation: Invocation, _place: Place) -> Outcome {
      let Some(word) = text_of(&invocation, "word").filter(|word| !word.is_empty()) else {
         toast("Type a word to look up");
         return Outcome::None;
      };
      let url = if tag == URBAN {
         format!("https://api.urbandictionary.com/v0/define?term={}", encode(&word))
      } else {
         format!("https://api.dictionaryapi.dev/api/v2/entries/en/{}", encode(&word.to_lowercase()))
      };
      let answer = match get_json(&url).await {
         Ok(json) => if tag == URBAN { urban(&word, &json) } else { defined(&word, &json) },
         Err(Failure::Missing) => None,
         Err(failure) => {
            toast(failure.text());
            return Outcome::None;
         },
      };
      let Some(answer) = answer else {
         toast(&format!("No definition found for {}", clip(&word, 40)));
         return Outcome::None;
      };
      if shared(&invocation) { Outcome::Send(answer) } else { Outcome::Reply(answer) }
   }
}
