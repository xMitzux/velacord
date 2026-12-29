use std::cell::RefCell;

use velacord_sdk::{
   Tree,
   app,
   data::Kind,
   events::{
      self,
      Event,
      Heard,
      Listener,
      Only,
   },
   rest::{
      self,
      Endpoint,
      Method,
      Request,
      Route,
   },
   screen,
};

const CREATED: u32 = 1;
const UPDATED: u32 = 2;
const LOADED: u32 = 3;
const MOST_WORDS: usize = 300;

#[derive(Clone, Copy, Default, PartialEq, Eq, velacord_sdk::Offers)]
enum Cover {
   #[default]
   #[offer(value = "stars", label = "Stars ****")]
   Stars,
   #[offer(value = "dots", label = "Dots ••••")]
   Dots,
   #[offer(value = "blocks", label = "Blocks ████")]
   Blocks,
}

impl Cover {
   const fn piece(self) -> &'static str {
      match self {
         Self::Stars => "\\*",
         Self::Dots => "•",
         Self::Blocks => "█",
      }
   }
}

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "words",
      title = "Words to hide",
      about = "One per line or separated by commas. Upper and lower case don't matter",
      usual = "",
      lines
   )]
   words:  String,
   #[option(
      key = "cover",
      title = "Cover them with",
      about = "What shows in place of each letter",
      usual = Cover::Stars
   )]
   cover:  Cover,
   #[option(
      key = "firstLetter",
      title = "Keep the first letter",
      about = "Shows the first letter so you can still tell which word it was",
      usual = false
   )]
   first:  bool,
   #[option(
      key = "inside",
      title = "Also inside longer words",
      about = "When off, only whole words are covered, so a short word doesn't hit longer harmless words",
      usual = false
   )]
   inside: bool,
}

#[derive(Default)]
struct State {
   words:        Vec<Vec<char>>,
   cover:        Cover,
   first:        bool,
   inside:       bool,
   hooks:        Vec<Listener>,
   interceptors: Vec<rest::Watch>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn fold(letter: char) -> char {
   letter.to_lowercase().next().unwrap_or(letter)
}

fn words_in(text: &str) -> Vec<Vec<char>> {
   let mut words: Vec<Vec<char>> = text
      .split([',', '\n'])
      .map(str::trim)
      .filter(|word| !word.is_empty())
      .map(|word| word.chars().map(fold).collect())
      .collect();
   words.sort_by_key(|word| std::cmp::Reverse(word.len()));
   words.dedup();
   words.truncate(MOST_WORDS);
   words
}

fn apply(options: &Options) {
   STATE.with_borrow_mut(|state| {
      state.words = words_in(&options.words);
      state.cover = options.cover;
      state.first = options.first;
      state.inside = options.inside;
   });
}

fn is_word_letter(letter: char) -> bool {
   letter.is_alphanumeric() || letter == '_'
}

fn protected_spans(letters: &[char]) -> Vec<bool> {
   let mut protected = vec![false; letters.len()];
   let mut start = 0;
   while start < letters.len() {
      if letters[start].is_whitespace() {
         start += 1;
         continue;
      }
      let mut end = start;
      while end < letters.len() && !letters[end].is_whitespace() {
         end += 1;
      }
      let token = letters[start..end].iter().collect::<String>();
      if token.contains("://")
         || token.contains("<:")
         || token.contains("<a:")
         || token.contains("<@")
         || token.contains("<#")
      {
         for flag in &mut protected[start..end] {
            *flag = true;
         }
      }
      start = end;
   }
   protected
}

fn censor(content: &str) -> Option<String> {
   STATE.with_borrow(|state| {
      if state.words.is_empty() {
         return None;
      }
      let letters = content.chars().collect::<Vec<_>>();
      let folded = letters
         .iter()
         .map(|letter| fold(*letter))
         .collect::<Vec<_>>();
      let protected = protected_spans(&letters);
      let mut covered = vec![false; letters.len()];
      let mut keep = vec![false; letters.len()];
      let mut changed = false;
      for start in 0..letters.len() {
         if !state.inside && start > 0 && is_word_letter(letters[start - 1]) {
            continue;
         }
         for word in &state.words {
            let end = start + word.len();
            if end > letters.len() || folded[start..end] != word[..] {
               continue;
            }
            if !state.inside && end < letters.len() && is_word_letter(letters[end]) {
               continue;
            }
            if protected[start..end].iter().any(|inside| *inside) {
               continue;
            }
            for index in start..end {
               if !letters[index].is_whitespace() {
                  covered[index] = true;
               }
            }
            if state.first {
               keep[start] = true;
            }
            changed = true;
            break;
         }
      }
      if !changed {
         return None;
      }
      let piece = state.cover.piece();
      let mut out = String::with_capacity(content.len() + 16);
      for (index, letter) in letters.iter().enumerate() {
         if covered[index] && !keep[index] {
            out.push_str(piece);
         } else {
            out.push(*letter);
         }
      }
      Some(out)
   })
}

fn quoted(text: &str) -> String {
   let mut out = String::from("\"");
   let mut rest = text;
   while let Some(at) = rest.find(|letter: char| letter < ' ' || matches!(letter, '"' | '\\')) {
      let (plain, special) = rest.split_at(at);
      out += plain;
      out += &match special.as_bytes()[0] {
         byte @ (b'"' | b'\\') => format!("\\{}", char::from(byte)),
         b'\n' => "\\n".to_owned(),
         byte => format!("\\u{byte:04x}"),
      };
      rest = &special[1..];
   }
   out + rest + "\""
}

fn mine(message: &Tree) -> bool {
   let author = message
      .at("author")
      .and_then(|author| author.at("id"))
      .and_then(|id| id.as_id().or_else(|| id.as_text()?.parse().ok()));
   author.is_some() && author == app::me()
}

fn clean(message: &Tree) -> bool {
   let mut changed = false;
   if !mine(message)
      && let Some(content) = message.text("content")
      && let Some(covered) = censor(&content)
   {
      changed |= message.change("content", &quoted(&covered));
   }
   if let Some(reference) = message
      .at("referenced_message")
      .filter(|reference| reference.sort() == Kind::Object)
   {
      changed |= clean(&reference);
   }
   changed
}

struct WordCensor;

#[velacord_sdk::plugin(
   options: Options,
   description: "Covers words you pick with stars in other people's messages, only on your screen",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for WordCensor {
   async fn start() -> Result<(), String> {
      apply(&Options::load());
      let all = Only::ALL;
      let hooks = vec![
         events::listen_first(CREATED, Event::MessageCreate, all)
            .map_err(|err| format!("no message events: {err:?}"))?,
         events::listen_first(UPDATED, Event::MessageUpdate, all)
            .map_err(|err| format!("no message events: {err:?}"))?,
      ];
      let interceptors = vec![rest::hold_answers(
         LOADED,
         &Route::to(Endpoint::Messages).only(Method::Get),
      )];
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.interceptors = interceptors;
      });
      Ok(())
   }

   fn passes(_tag: u32, payload: &Heard) -> bool {
      if STATE.with_borrow(|state| state.words.is_empty()) {
         return true;
      }
      clean(payload);
      true
   }

   async fn held(_tag: u32, _request: Request, status: u16, body: &Tree) -> Option<(u16, String)> {
      if !(200..300).contains(&status) || STATE.with_borrow(|state| state.words.is_empty()) {
         return None;
      }
      if body.sort() == Kind::List {
         for message in body.items() {
            clean(&message);
         }
      }
      None
   }

   async fn changed(key: OptionsKey, options: Options) {
      apply(&options);
      if key == OptionsKey::Words {
         let count = STATE.with_borrow(|state| state.words.len());
         if count > 0 {
            screen::toast(&format!(
               "Covering {count} {} in new and freshly loaded messages",
               if count == 1 { "word" } else { "words" }
            ));
         }
      }
   }
}
