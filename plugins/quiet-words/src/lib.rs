mod cache;
mod notice;
mod opts;

use std::cell::RefCell;

use exports::velacord::plugin::rewrite_handler::Verdict;
use velacord::plugin::{
   gateway::{
      Filter,
      Payload,
      Subscription,
   },
   host::current_user,
   rewrite::intercept,
   settings::{
      Value as SettingValue,
      define,
   },
};

const MESSAGES: u32 = 1;

#[derive(Clone, Default)]
struct Options {
   words:     Vec<String>,
   whole:     bool,
   dms:       bool,
   personal:  bool,
}

#[derive(Default)]
struct State {
   hooks:   Vec<Subscription>,
   options: Options,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn load_options() -> Options {
   Options {
      words:    opts::words("words", "")
         .split([',', '\n'])
         .map(|word| word.trim().to_lowercase())
         .filter(|word| !word.is_empty())
         .collect(),
      whole:    opts::flag("whole", true),
      dms:      opts::flag("dms", false),
      personal: opts::flag("personal", false),
   }
}

fn is_word_letter(letter: char) -> bool {
   letter.is_alphanumeric() || letter == '_'
}

fn contains(text: &str, word: &str, whole: bool) -> bool {
   if !whole {
      return text.contains(word);
   }
   let mut from = 0;
   while let Some(found) = text[from..].find(word) {
      let start = from + found;
      let end = start + word.len();
      let before = text[..start].chars().next_back().is_none_or(|letter| !is_word_letter(letter));
      let after = text[end..].chars().next().is_none_or(|letter| !is_word_letter(letter));
      if before && after {
         return true;
      }
      from = start + word.chars().next().map_or(1, char::len_utf8);
   }
   false
}

fn matches(payload: &Payload) -> bool {
   let Some(me) = current_user() else {
      return false;
   };
   if payload.author() == Some(me) || notice::already_silent(payload) {
      return false;
   }
   let json = payload.json();
   let ping = notice::classify(&json, me);
   STATE.with_borrow(|state| {
      let options = &state.options;
      if options.words.is_empty() {
         return false;
      }
      if matches!(ping, notice::Ping::Direct | notice::Ping::Group) && !options.dms {
         return false;
      }
      if matches!(ping, notice::Ping::Mention | notice::Ping::Reply) && !options.personal {
         return false;
      }
      let mut text = cache::text(&json, "content").unwrap_or_default().to_lowercase();
      for embed in json.get("embeds").map(|list| list.items()).unwrap_or_default() {
         for key in ["title", "description"] {
            if let Some(more) = cache::text(&embed, key) {
               text.push('\n');
               text.push_str(&more.to_lowercase());
            }
         }
      }
      options.words.iter().any(|word| contains(&text, word, options.whole))
   })
}

struct QuietWords;

#[velacord_sdk::plugin(
   grants: [rewrite],
   description: "Keeps @everyone, role pings and other notifications quiet when the message contains words you pick, like giveaway or reminder, while the message still shows",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for QuietWords {
   async fn init() -> Result<(), String> {
      define(&[
         opts::lines(
            "words",
            "Quiet words",
            "One word or phrase per line, or separated by commas. Letter case doesn't matter",
            "",
         ),
         opts::switch("whole", "Whole words only", "Match giveaway but not giveaways", true),
         opts::switch(
            "personal",
            "Also mentions of me",
            "Messages that mention or reply to me stay quiet too when they contain a quiet word",
            false,
         ),
         opts::switch(
            "dms",
            "Also direct messages",
            "Direct messages and group chats stay quiet too when they contain a quiet word",
            false,
         ),
      ]);
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let hook = intercept(MESSAGES, "MESSAGE_CREATE", all)?;
      STATE.with_borrow_mut(|state| {
         state.hooks = vec![hook];
         state.options = load_options();
      });
      Ok(())
   }

   fn rewrite(tag: u32, payload: &Payload) -> Verdict {
      if tag == MESSAGES && matches(payload) {
         notice::silence(payload);
      }
      Verdict::Keep
   }

   async fn setting_changed(_key: String, _value: SettingValue) {
      STATE.with_borrow_mut(|state| state.options = load_options());
   }
}
