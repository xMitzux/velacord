use std::cell::RefCell;

use exports::velacord::plugin::messages_handler::Verdict;
use velacord::plugin::{
   log::{
      Level,
      write,
   },
   messages::{
      SendHook,
      hook_send,
   },
   regex::{
      Pattern,
      PatternFlags,
   },
   types::Place,
   ui::toast,
};

const OUTGOING: u32 = 1;
const ARROW: &str = "=>";

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "rules",
      title = "Rules",
      description = "One rule per line: what you type, then =>, then what gets sent. Between slashes, like /colou?r/gi=>hue, the first part is a regex. A rule can't add a link to another site",
      default = "",
      multiline
   )]
   rules: String,
}

enum Search {
   Exact(String),
   Regex(Pattern),
}

struct Rule {
   search:      Search,
   replacement: String,
}

impl Rule {
   fn read(line: &str) -> Option<Result<Self, String>> {
      let (typed, replacement) = line.split_once(ARROW)?;
      if typed.is_empty() {
         return None;
      }
      let search = match between_slashes(typed) {
         Some((source, letters)) => compile(source, letters).map(Search::Regex),
         None => Ok(Search::Exact(typed.to_owned())),
      };
      Some(search.map(|search| {
         Self {
            search,
            replacement: replacement.to_owned(),
         }
      }))
   }

   fn apply(&self, text: &str) -> String {
      match &self.search {
         Search::Exact(typed) => text.replace(typed, &self.replacement),
         Search::Regex(pattern) => pattern.replace(text, &self.replacement),
      }
   }
}

#[derive(Default)]
struct State {
   rules: Vec<Rule>,
   hook:  Option<SendHook>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn between_slashes(typed: &str) -> Option<(&str, &str)> {
   typed
      .strip_prefix('/')?
      .rsplit_once('/')
      .filter(|(source, _)| !source.is_empty())
}

fn compile(source: &str, letters: &str) -> Result<Pattern, String> {
   let mut flags = PatternFlags::empty();
   for letter in letters.trim().chars() {
      flags |= match letter {
         'g' => PatternFlags::GLOBAL,
         'i' => PatternFlags::IGNORE_CASE,
         'm' => PatternFlags::MULTILINE,
         's' => PatternFlags::DOT_ALL,
         'u' => PatternFlags::UNICODE,
         other => return Err(format!("the letter {other} after the last slash is not known")),
      };
   }
   Pattern::parse(source, flags)
}

fn load_rules(options: &Options) -> usize {
   let mut rules = Vec::new();
   let mut broken = 0;
   for (index, line) in options.rules.lines().enumerate() {
      match Rule::read(line) {
         Some(Ok(rule)) => rules.push(rule),
         Some(Err(reason)) => {
            broken += 1;
            write(Level::Warn, &format!("text-replace: rule in line {} is skipped: {reason}", index + 1));
         },
         None => {},
      }
   }
   STATE.with_borrow_mut(|state| state.rules = rules);
   broken
}

struct TextReplace;

#[velacord_sdk::plugin(
   settings: Options,
   grants: [messages],
   description: "Swaps words in your messages for others when you send them, following your own list of rules",
   version: "0.3.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for TextReplace {
   async fn init() -> Result<(), String> {
      load_rules(&Options::load());
      STATE.with_borrow_mut(|state| state.hook = Some(hook_send(OUTGOING)));
      Ok(())
   }

   fn send(_tag: u32, text: String, _place: Place) -> Verdict {
      let replaced = STATE.with_borrow(|state| {
         state
            .rules
            .iter()
            .fold(text.clone(), |current, rule| rule.apply(&current))
      });
      if replaced == text {
         Verdict::Keep
      } else {
         Verdict::Replace(replaced)
      }
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      let broken = load_rules(&options);
      if broken > 0 {
         toast(&format!("{broken} rule(s) have an invalid regex"));
      }
   }
}
