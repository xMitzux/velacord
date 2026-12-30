use velacord_sdk::{
   Tree,
   coding,
   commands,
   commands::{
      Call,
      Field,
      Given,
      Slash,
      Takes,
   },
   screen,
   web,
   web::Missed,
};

const DEFINE: u32 = 1;
const URBAN: u32 = 2;
const MOST_MEANINGS: usize = 3;
const MOST_DEFINITIONS: usize = 2;
const LONGEST_REPLY: usize = 1900;

fn its_text(invocation: &Call, name: &str) -> Option<String> {
   invocation.given.iter().find_map(|argument| {
      match &argument.1 {
         Given::Text(text) if argument.0 == name => Some(text.trim().to_owned()),
         _ => None,
      }
   })
}

fn shared(invocation: &Call) -> bool {
   invocation
      .given
      .iter()
      .any(|argument| argument.0 == "share" && matches!(argument.1, Given::Truth(true)))
}

fn options(word: &str) -> Vec<Field> {
   vec![
      Field::text("word", word).needed().up_to(100),
      Field::new(
         Takes::Truth,
         "share",
         "Send the answer in chat for everyone. Off shows it only to you",
      ),
   ]
}

fn clip(text: &str, most: usize) -> String {
   let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
   if flat.chars().count() <= most {
      return flat;
   }
   format!(
      "{}…",
      flat.chars().take(most).collect::<String>().trim_end()
   )
}

fn defined(word: &str, json: &Tree) -> Option<String> {
   let entry = json.items().into_iter().next()?;
   let title = entry.word("word").unwrap_or_else(|| word.to_owned());
   let mut text = format!("📖 **{title}**");
   if let Some(sound) = entry.word("phonetic") {
      text.push_str(&format!("  {sound}"));
   }
   let mut any = false;
   for meaning in entry.list("meanings").iter().take(MOST_MEANINGS) {
      let part = meaning
         .word("partOfSpeech")
         .unwrap_or_else(|| "meaning".to_owned());
      text.push_str(&format!("\n*{part}*"));
      let definitions = meaning.list("definitions");
      for (index, definition) in definitions.iter().take(MOST_DEFINITIONS).enumerate() {
         let Some(said) = definition.word("definition") else {
            continue;
         };
         any = true;
         text.push_str(&format!("\n{}. {}", index + 1, clip(&said, 300)));
         if let Some(example) = definition.word("example") {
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

fn urban(word: &str, json: &Tree) -> Option<String> {
   let list = json.at("list")?.items();
   let best = list.iter().max_by_key(|entry| {
      let up = entry.whole("thumbs_up").unwrap_or(0);
      let down = entry.whole("thumbs_down").unwrap_or(0);
      up - down
   })?;
   let title = best.word("word").unwrap_or_else(|| word.to_owned());
   let definition = unbracket(&best.word("definition")?);
   let mut text = format!(
      "🏙️ **{title}** on Urban Dictionary\n{}",
      clip(&definition, 900)
   );
   if let Some(example) = best.word("example") {
      let example = unbracket(&example);
      let quoted = clip(&example, 400);
      text.push_str(&format!("\n> *{quoted}*"));
   }
   let up = best.whole("thumbs_up").unwrap_or(0);
   let down = best.whole("thumbs_down").unwrap_or(0);
   text.push_str(&format!("\n👍 {up}  👎 {down}"));
   Some(clip_lines(&text))
}

struct Dictionary;

#[velacord_sdk::plugin(
   description: "Adds /define to look up an English word and /urban for slang on Urban Dictionary, shown only to you unless you share it",
   warning: "Sends the word you look up to dictionaryapi.dev for /define or to Urban Dictionary for /urban",
   version: "1.0.1",
   author: "Velacord",
)]
impl Plugin for Dictionary {
   async fn start() -> Result<(), String> {
      let added = [
         (
            DEFINE,
            "define",
            "Look up what an English word means",
            "The English word to look up",
         ),
         (
            URBAN,
            "urban",
            "Look up slang on Urban Dictionary",
            "The slang word or phrase",
         ),
      ]
      .map(|(tag, name, description, word)| {
         Slash::new(name, description).asks(options(word)).offer(tag)
      });
      if !added.contains(&true) {
         return Err("none of the commands could be added".to_owned());
      }
      Ok(())
   }

   async fn run(tag: u32, invocation: Call) -> commands::Answer {
      let Some(word) = its_text(&invocation, "word").filter(|word| !word.is_empty()) else {
         screen::toast("Type a word to look up");
         return commands::Answer::Nothing;
      };
      let url = if tag == URBAN {
         format!(
            "https://api.urbandictionary.com/v0/define?term={}",
            coding::percent(&word)
         )
      } else {
         format!(
            "https://api.dictionaryapi.dev/api/v2/entries/en/{}",
            coding::percent(&word.to_lowercase())
         )
      };
      let answer = match web::load::<Tree>(url).await {
         Ok(json) => {
            if tag == URBAN {
               urban(&word, &json)
            } else {
               defined(&word, &json)
            }
         },
         Err(Missed::Nothing) => None,
         Err(failure) => {
            screen::toast(failure.sentence());
            return commands::Answer::Nothing;
         },
      };
      let Some(answer) = answer else {
         screen::toast(&format!("No definition found for {}", clip(&word, 40)));
         return commands::Answer::Nothing;
      };
      if shared(&invocation) {
         commands::Answer::Send(answer)
      } else {
         commands::Answer::Reply(answer)
      }
   }
}
