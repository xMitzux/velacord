use std::collections::HashMap;

use velacord_sdk::{
   Hold,
   app,
   events,
   events::{
      Event,
      Heard,
      Only,
   },
   marks::{
      Drawing,
      Notes,
      Place,
   },
   past,
   screen,
};

const MOST_SHOWN: usize = 6;
const LONGEST_CODE: usize = 8;
const MUTED: u32 = 0xFF94_9BA4;

const KNOWN: &[(&str, &str)] = &[
   ("j", "joking"),
   ("hj", "half joking"),
   ("nj", "not joking"),
   ("s", "sarcastic"),
   ("sarc", "sarcastic"),
   ("srs", "serious"),
   ("nsrs", "not serious"),
   ("gen", "genuine"),
   ("g", "genuine"),
   ("genq", "genuine question"),
   ("gq", "genuine question"),
   ("lh", "light-hearted"),
   ("nm", "not mad"),
   ("lu", "a little upset"),
   ("pos", "positive"),
   ("pc", "positive"),
   ("neu", "neutral"),
   ("neg", "negative"),
   ("nc", "negative"),
   ("p", "platonic"),
   ("r", "romantic"),
   ("t", "teasing"),
   ("ij", "inside joke"),
   ("ref", "reference"),
   ("rh", "rhetorical question"),
   ("rt", "rhetorical question"),
   ("hyp", "exaggerating"),
   ("ex", "exaggerating"),
   ("m", "metaphor"),
   ("li", "literally"),
   ("l", "song lyrics"),
   ("ly", "song lyrics"),
   ("c", "copypasta"),
   ("q", "quote"),
   ("nay", "not directed at you"),
   ("ay", "directed at you"),
   ("nbh", "not about anyone here"),
   ("nsb", "not subtweeting"),
   ("nbr", "not being rude"),
   ("ot", "off topic"),
   ("th", "threat"),
   ("cb", "clickbait"),
   ("f", "fake"),
   ("x", "sexual meaning"),
   ("nx", "no sexual meaning"),
];

velacord_sdk::options! {
   prefix = line("/"),
      "Tag start",
      "What comes before a tone tag, usually /";

   custom = line,
      "Your own tags",
      "Extra tags and their meaning, like jk=joking; nf=not forced";

   own = switch(off),
      "In your own messages too",
      "Also explain the tags in messages you send";
}

struct Rules {
   prefix:  String,
   meaning: HashMap<String, String>,
   own:     bool,
}

impl Rules {
   fn from(options: &Options) -> Self {
      let mut meaning = KNOWN
         .iter()
         .map(|(code, text)| ((*code).to_owned(), (*text).to_owned()))
         .collect::<HashMap<_, _>>();
      for pair in options.custom.split([';', '\n']) {
         let Some((code, text)) = pair.split_once('=') else {
            continue;
         };
         let code = code
            .trim()
            .trim_start_matches(options.prefix.trim())
            .to_lowercase();
         let text = text.trim();
         if !code.is_empty() && code.len() <= LONGEST_CODE && !text.is_empty() {
            meaning.insert(code, text.to_owned());
         }
      }
      let prefix = options.prefix.trim();
      Self {
         prefix: if prefix.is_empty() {
            "/".to_owned()
         } else {
            prefix.to_owned()
         },
         meaning,
         own: options.own,
      }
   }
}

#[derive(Default)]
struct State {
   found: Notes<Vec<(String, String)>>,
   rules: Option<Rules>,
}

velacord_sdk::memory! {
   STATE: State;
}

fn with_rules<T>(read: impl FnOnce(&Rules) -> T) -> T {
   STATE.with_borrow_mut(|state| {
      read(
         state
            .rules
            .get_or_insert_with(|| Rules::from(&Options::load())),
      )
   })
}

fn ends_word(tail: &str) -> bool {
   let mut letters = tail.chars();
   match letters.next() {
      None => true,
      Some('.') => letters.next().is_none_or(char::is_whitespace),
      Some(letter) => {
         letter.is_whitespace()
            || matches!(letter, ',' | '!' | '?' | ')' | ']' | '"' | '\'' | ':' | ';')
      },
   }
}

fn tags_in(content: &str, rules: &Rules) -> Vec<(String, String)> {
   let mut found: Vec<(String, String)> = Vec::new();
   let mut in_code = false;
   for line in content.lines() {
      if line.trim_start().starts_with("```") {
         in_code = !in_code;
         continue;
      }
      if in_code {
         continue;
      }
      let mut rest = line;
      let mut before = ' ';
      while let Some(at) = rest.find(&rules.prefix) {
         let ahead = &rest[..at];
         let previous = ahead.chars().last().unwrap_or(before);
         let after = &rest[at + rules.prefix.len()..];
         let code = after
            .chars()
            .take_while(char::is_ascii_alphabetic)
            .collect::<String>()
            .to_lowercase();
         let tail = &after[code.len()..];
         let boundary_before =
            previous.is_whitespace() || matches!(previous, '(' | '[' | '"' | '\'');
         if boundary_before
            && ends_word(tail)
            && !code.is_empty()
            && let Some(text) = rules.meaning.get(&code)
         {
            let shown = format!("{}{code}", rules.prefix);
            if !found.iter().any(|(seen, _)| *seen == shown) && found.len() < MOST_SHOWN {
               found.push((shown, text.clone()));
            }
         }
         before = rest[..at + rules.prefix.len()]
            .chars()
            .last()
            .unwrap_or(' ');
         rest = &rest[at + rules.prefix.len()..];
      }
   }
   found
}

fn note(id: u64, tags: Vec<(String, String)>) {
   STATE.with_borrow_mut(|state| state.found.set(id, (!tags.is_empty()).then_some(tags)));
}

fn read(content: &str, author: Option<u64>) -> Vec<(String, String)> {
   with_rules(|rules| {
      if !rules.own && author.is_some() && author == app::me() {
         return Vec::new();
      }
      tags_in(content, rules)
   })
}

struct ToneIndicators;

#[velacord_sdk::plugin(
   options: Options,
   description: "Explains tone tags like /j or /srs under the messages that use them",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for ToneIndicators {
   async fn start() -> Result<(), String> {
      STATE
         .with_borrow_mut(|state| state.found.draws_at(0u32, Place::MessageContent, 0))
         .map_err(|_| "This Discord version has no room under messages for plugins".to_owned())?;
      events::listen(0u32, Event::MessageUpdate, Only::ALL).offer("updates can't be followed here");
      Ok(())
   }

   async fn heard(_tag: u32, message: &Heard) {
      if let (Some(id), Some(content)) = (message.id("id"), message.content()) {
         note(id, read(&content, message.author()));
      }
   }

   fn draw(_tag: u32, id: u64) -> Option<Drawing> {
      STATE.with_borrow_mut(|state| {
         let lines = state
            .found
            .of(id, 0u32)?
            .iter()
            .map(|(code, meaning)| format!("{code} {meaning}"))
            .collect::<Vec<_>>();
         Some(Drawing::words(lines.join(" · "), MUTED))
      })
   }

   async fn later(_tag: u32, id: u64) {
      let tags = past::message(id).await.map(|message| {
         let content = message.content().unwrap_or_default();
         read(&content, message.author())
      });
      note(id, tags.unwrap_or_default());
   }

   async fn changed(_key: OptionsKey, options: Options) {
      STATE.with_borrow_mut(|state| {
         state.rules = Some(Rules::from(&options));
         state.found.start_over();
      });
      screen::toast("Saved");
   }
}
