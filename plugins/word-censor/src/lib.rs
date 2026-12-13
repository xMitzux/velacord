use std::cell::RefCell;

use exports::velacord::plugin::rewrite_handler::Verdict;
use velacord::plugin::{
   discord::{
      Interceptor,
      Method,
      Request,
      Response,
      Route,
   },
   discord_write::intercept_responses,
   entities::Body,
   gateway::{
      Filter,
      Payload,
      Subscription,
   },
   host::current_user,
   json::{
      Kind,
      Value,
   },
   log::{
      Level,
      write,
   },
   rewrite::{
      intercept,
      set_raw_json,
   },
   ui::toast,
};
use velacord_sdk::{
   Api,
   Event,
};

const PLUGIN: &str = "word-censor";
const CREATED: u32 = 1;
const UPDATED: u32 = 2;
const LOADED: u32 = 3;
const MOST_WORDS: usize = 300;

#[derive(Clone, Copy, Default, PartialEq, Eq, velacord_sdk::Choice)]
enum Cover {
   #[default]
   #[choice(value = "stars", label = "Stars ****")]
   Stars,
   #[choice(value = "dots", label = "Dots ••••")]
   Dots,
   #[choice(value = "blocks", label = "Blocks ████")]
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

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "words",
      title = "Words to hide",
      description = "One per line or separated by commas. Upper and lower case don't matter",
      default = "",
      multiline
   )]
   words:       String,
   #[setting(
      key = "cover",
      title = "Cover them with",
      description = "What shows in place of each letter",
      default = Cover::Stars
   )]
   cover:       Cover,
   #[setting(
      key = "firstLetter",
      title = "Keep the first letter",
      description = "Shows the first letter so you can still tell which word it was",
      default = false
   )]
   first:       bool,
   #[setting(
      key = "inside",
      title = "Also inside longer words",
      description = "When off, only whole words are covered, so a short word doesn't hit longer harmless words",
      default = false
   )]
   inside:      bool,
}

#[derive(Default)]
struct State {
   words:        Vec<Vec<char>>,
   cover:        Cover,
   first:        bool,
   inside:       bool,
   hooks:        Vec<Subscription>,
   interceptors: Vec<Interceptor>,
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
      if token.contains("://") || token.contains("<:") || token.contains("<a:") || token.contains("<@") || token.contains("<#") {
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
      let folded = letters.iter().map(|letter| fold(*letter)).collect::<Vec<_>>();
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
   let mut out = String::with_capacity(text.len() + 2);
   out.push('"');
   for letter in text.chars() {
      match letter {
         '"' => out.push_str("\\\""),
         '\\' => out.push_str("\\\\"),
         '\n' => out.push_str("\\n"),
         '\r' => out.push_str("\\r"),
         '\t' => out.push_str("\\t"),
         letter if u32::from(letter) < 0x20 => out.push_str(&format!("\\u{:04x}", u32::from(letter))),
         letter => out.push(letter),
      }
   }
   out.push('"');
   out
}

fn mine(message: &Value) -> bool {
   let author = message
      .get("author")
      .and_then(|author| author.get("id"))
      .and_then(|id| id.unsigned().or_else(|| id.text()?.parse().ok()));
   author.is_some() && author == current_user()
}

fn clean(message: &Value) -> bool {
   let mut changed = false;
   if !mine(message)
      && let Some(content) = message.get("content").and_then(|content| content.text())
      && let Some(covered) = censor(&content)
   {
      changed |= message.set("content", &quoted(&covered));
   }
   if let Some(reference) = message.get("referenced_message").filter(|reference| reference.kind() == Kind::Object)
      && clean(&reference)
   {
      changed |= message.set("referenced_message", &reference.to_text());
   }
   changed
}

struct WordCensor;

#[velacord_sdk::plugin(
   grants: [rewrite, discord_write],
   settings: Options,
   description: "Covers words you pick with stars in other people's messages, only on your screen",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for WordCensor {
   async fn init() -> Result<(), String> {
      apply(&Options::load());
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let hooks = vec![
         intercept(CREATED, Event::MessageCreate.name(), all).map_err(|err| format!("no message events: {err:?}"))?,
         intercept(UPDATED, Event::MessageUpdate.name(), all).map_err(|err| format!("no message events: {err:?}"))?,
      ];
      let interceptors = vec![intercept_responses(LOADED, &Route {
         method:   Some(Method::Get),
         endpoint: Api::Messages.into(),
      })];
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.interceptors = interceptors;
      });
      Ok(())
   }

   fn rewrite(_tag: u32, payload: &Payload) -> Verdict {
      if STATE.with_borrow(|state| state.words.is_empty()) {
         return Verdict::Keep;
      }
      let json = payload.json();
      if clean(&json)
         && let Err(err) = set_raw_json(payload, &json.to_text())
      {
         write(Level::Info, &format!("{PLUGIN}: rewrite: {err:?}"));
      }
      Verdict::Keep
   }

   async fn discord_rewrite_response(_tag: u32, _request: Request, status: u16, body: &Body) -> Option<Response> {
      if !(200..300).contains(&status) || STATE.with_borrow(|state| state.words.is_empty()) {
         return None;
      }
      let list = Value::parse(&body.text()?)?;
      if list.kind() != Kind::Array {
         return None;
      }
      let items = list.items();
      let mut changed = false;
      for message in &items {
         changed |= clean(message);
      }
      if !changed {
         return None;
      }
      Some(Response {
         status,
         body: format!("[{}]", items.iter().map(Value::to_text).collect::<Vec<_>>().join(",")),
      })
   }

   async fn setting_changed(key: OptionsKey, options: Options) {
      apply(&options);
      if key == OptionsKey::Words {
         let count = STATE.with_borrow(|state| state.words.len());
         if count > 0 {
            toast(&format!(
               "Covering {count} {} in new and freshly loaded messages",
               if count == 1 { "word" } else { "words" }
            ));
         }
      }
   }
}
