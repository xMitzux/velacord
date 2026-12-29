mod words;

use std::cell::RefCell;

use velacord_sdk::{
   Spot,
   Verdict,
   typing::{
      self,
      Moment,
   },
};

use crate::words::{
   map_plain,
   protected,
};

#[derive(Clone, velacord_sdk::Options)]
struct Options {
   #[option(
      key = "sentences",
      title = "Capital letter at the start of sentences",
      usual = true
   )]
   sentences:     bool,
   #[option(
      key = "pronoun",
      title = "Write i as I",
      about = "Also i'm, i'll, i've and i'd",
      usual = true
   )]
   pronoun:       bool,
   #[option(
      key = "period",
      title = "End with a period",
      about = "Adds a period when the last sentence ends without punctuation",
      usual = false
   )]
   period:        bool,
   #[option(
      key = "skipOneWord",
      title = "Leave one-word messages alone",
      about = "So lol stays lol and doesn't turn into Lol",
      usual = true
   )]
   skip_one_word: bool,
}

thread_local! {
   static OPTIONS: RefCell<Option<Options>> = const { RefCell::new(None) };
   static HOOK: RefCell<Option<typing::Watch>> = const { RefCell::new(None) };
}

fn options() -> Options {
   OPTIONS.with_borrow_mut(|cached| cached.get_or_insert_with(Options::load).clone())
}

fn pronoun(word: &str) -> Option<String> {
   let core = word.trim_end_matches(|letter: char| {
      !letter.is_alphanumeric() && letter != '\'' && letter != '’'
   });
   let rest = &word[core.len()..];
   let fixed = match core {
      "i" => "I",
      "i'm" => "I'm",
      "i’m" => "I’m",
      "i'll" => "I'll",
      "i’ll" => "I’ll",
      "i've" => "I've",
      "i’ve" => "I’ve",
      "i'd" => "I'd",
      "i’d" => "I’d",
      _ => return None,
   };
   Some(format!("{fixed}{rest}"))
}

fn capitalized(word: &str) -> String {
   let mut letters = word.chars();
   match letters.next() {
      Some(first) if first.is_lowercase() => first.to_uppercase().chain(letters).collect(),
      _ => word.to_owned(),
   }
}

fn ends_sentence(word: &str) -> bool {
   let trimmed = word.trim_end_matches(['"', '\'', ')', '*', '_', '’', '”']);
   trimmed.ends_with(['.', '!', '?']) && !trimmed.ends_with("...") && !is_abbreviation(trimmed)
}

fn is_abbreviation(word: &str) -> bool {
   let lower = word.to_lowercase();
   matches!(
      lower.as_str(),
      "e.g." | "i.e." | "etc." | "vs." | "z.b." | "bzw." | "u.a." | "ca." | "mr." | "mrs." | "dr."
   )
}

fn polish(text: &str, options: &Options) -> String {
   let mut fresh = true;
   let mut body = map_plain(text, |plain| {
      let mut out = String::with_capacity(plain.len() + 4);
      let mut word = String::new();
      let finish = |word: &mut String, out: &mut String, fresh: &mut bool| {
         if word.is_empty() {
            return;
         }
         if protected(word) {
            out.push_str(word);
            *fresh = false;
         } else {
            let mut shaped = word.clone();
            if options.pronoun
               && let Some(fixed) = pronoun(&shaped)
            {
               shaped = fixed;
            }
            if options.sentences && *fresh && shaped.chars().next().is_some_and(char::is_alphabetic)
            {
               shaped = capitalized(&shaped);
            }
            *fresh = ends_sentence(&shaped);
            out.push_str(&shaped);
         }
         word.clear();
      };
      for letter in plain.chars() {
         if letter.is_whitespace() {
            finish(&mut word, &mut out, &mut fresh);
            if letter == '\n' {
               fresh = true;
            }
            out.push(letter);
         } else {
            word.push(letter);
         }
      }
      finish(&mut word, &mut out, &mut fresh);
      out
   });
   if options.period {
      let trimmed = body.trim_end();
      let last = trimmed.chars().last();
      if last.is_some_and(char::is_alphanumeric) && !trimmed.contains('\n') {
         let last_word = trimmed.split_whitespace().last().unwrap_or_default();
         if !protected(last_word) {
            body = format!("{trimmed}.");
         }
      }
   }
   body
}

struct AutoCapitalize;

#[velacord_sdk::plugin(
   options: Options,
   description: "Starts your sentences with a capital letter and writes i as I in the messages you send, leaving links, mentions and code alone",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for AutoCapitalize {
   async fn start() -> Result<(), String> {
      HOOK.set(Some(typing::follow(0u32, Moment::Send)?));
      Ok(())
   }

   fn before_send(_tag: u32, text: String, _place: Spot) -> Verdict {
      let options = options();
      if text.starts_with('/') || text.trim().is_empty() {
         return Verdict::Keep;
      }
      if options.skip_one_word && text.split_whitespace().count() < 2 {
         return Verdict::Keep;
      }
      let result = polish(&text, &options);
      if result == text {
         Verdict::Keep
      } else {
         Verdict::Swap(result)
      }
   }

   async fn changed(_key: OptionsKey, options: Options) {
      OPTIONS.set(Some(options));
   }
}
