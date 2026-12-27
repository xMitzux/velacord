use crate::{
   Options,
   velacord::plugin::{
      json::Value,
      regex::{
         Pattern,
         PatternFlags,
      },
   },
};

const EMBED_TEXTS: [&str; 2] = ["title", "description"];
const FIELD_TEXTS: [&str; 2] = ["name", "value"];

enum Entry {
   Word(String),
   Regex(Pattern),
}

#[derive(Default)]
pub struct Blocklist {
   entries:        Vec<Entry>,
   case_sensitive: bool,
   check_embeds:   bool,
}

impl Blocklist {
   pub fn from_options(options: &Options) -> (Self, Vec<(usize, String)>) {
      let mut broken = Vec::new();
      let entries = if options.use_regex {
         patterns(options, &mut broken)
      } else {
         words(options)
      };
      let blocklist = Self {
         entries,
         case_sensitive: options.case_sensitive,
         check_embeds: options.check_embeds,
      };
      (blocklist, broken)
   }

   pub const fn is_empty(&self) -> bool {
      self.entries.is_empty()
   }

   pub fn hides(&self, message: &Value) -> bool {
      if self.is_empty() {
         return false;
      }
      let mut texts = Vec::new();
      self.collect_texts(message, &mut texts);
      for snapshot in list(message, "message_snapshots") {
         if let Some(forwarded) = snapshot.get("message") {
            self.collect_texts(&forwarded, &mut texts);
         }
      }
      texts.iter().any(|text| self.matches(text))
   }

   fn collect_texts(&self, message: &Value, texts: &mut Vec<String>) {
      push_texts(message, &["content"], texts);
      if !self.check_embeds {
         return;
      }
      for embed in list(message, "embeds") {
         push_texts(&embed, &EMBED_TEXTS, texts);
         for field in list(&embed, "fields") {
            push_texts(&field, &FIELD_TEXTS, texts);
         }
      }
   }

   fn matches(&self, text: &str) -> bool {
      let compared = if self.case_sensitive {
         text.to_owned()
      } else {
         text.to_lowercase()
      };
      self.entries.iter().any(|entry| {
         match entry {
            Entry::Word(word) => has_word(&compared, word),
            Entry::Regex(pattern) => !pattern.find(text).is_empty(),
         }
      })
   }
}

fn words(options: &Options) -> Vec<Entry> {
   options
      .blocked_words
      .split([',', '\n'])
      .map(str::trim)
      .filter(|word| !word.is_empty())
      .map(|word| {
         if options.case_sensitive {
            Entry::Word(word.to_owned())
         } else {
            Entry::Word(word.to_lowercase())
         }
      })
      .collect()
}

fn patterns(options: &Options, broken: &mut Vec<(usize, String)>) -> Vec<Entry> {
   let flags = if options.case_sensitive {
      PatternFlags::empty()
   } else {
      PatternFlags::IGNORE_CASE
   };
   let mut entries = Vec::new();
   for (index, line) in options.blocked_words.lines().enumerate() {
      let source = line.trim();
      if source.is_empty() {
         continue;
      }
      match Pattern::parse(source, flags) {
         Ok(pattern) => entries.push(Entry::Regex(pattern)),
         Err(reason) => broken.push((index + 1, reason)),
      }
   }
   entries
}

fn list(object: &Value, key: &str) -> Vec<Value> {
   object.get(key).map(|found| found.items()).unwrap_or_default()
}

fn push_texts(object: &Value, keys: &[&str], texts: &mut Vec<String>) {
   let found = keys
      .iter()
      .filter_map(|key| object.get(key)?.text())
      .filter(|text| !text.is_empty());
   texts.extend(found);
}

fn in_one_word(left: Option<char>, right: Option<char>) -> bool {
   left.is_some_and(char::is_alphanumeric) && right.is_some_and(char::is_alphanumeric)
}

fn has_word(text: &str, word: &str) -> bool {
   let first = word.chars().next();
   let last = word.chars().next_back();
   text.match_indices(word).any(|(start, found)| {
      let before = text[..start].chars().next_back();
      let after = text[start + found.len()..].chars().next();
      !in_one_word(before, first) && !in_one_word(last, after)
   })
}
