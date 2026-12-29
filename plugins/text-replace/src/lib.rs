use std::cell::RefCell;

use velacord_sdk::{
   Spot,
   Verdict,
   app,
   pattern::{
      Matcher,
      Mode,
   },
   screen,
   typing::{
      self,
      Moment,
   },
};

const OUTGOING: u32 = 1;
const ARROW: &str = "=>";

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "rules",
      title = "Rules",
      about = "One rule per line: what you type, then =>, then what gets sent. Between slashes, like /colou?r/gi=>hue, the first part is a regex. A rule can't add a link to another site",
      usual = "",
      lines
   )]
   rules: String,
}

enum Search {
   Exact(String),
   Regex(Matcher),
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
         Search::Regex(pattern) => pattern.swap(text, &self.replacement),
      }
   }
}

#[derive(Default)]
struct State {
   rules: Vec<Rule>,
   hook:  Option<typing::Watch>,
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

fn compile(source: &str, letters: &str) -> Result<Matcher, String> {
   let mut flags = Mode::empty();
   for letter in letters.trim().chars() {
      flags |= match letter {
         'g' => Mode::EVERY,
         'i' => Mode::ANY_CASE,
         'm' => Mode::BY_LINE,
         's' => Mode::DOT_IS_ALL,
         'u' => Mode::UNICODE,
         other => {
            return Err(format!(
               "the letter {other} after the last slash is not known"
            ));
         },
      };
   }
   Matcher::new(source, flags)
}

fn load_rules(options: &Options) -> usize {
   let mut rules = Vec::new();
   let mut broken = 0;
   for (index, line) in options.rules.lines().enumerate() {
      match Rule::read(line) {
         Some(Ok(rule)) => rules.push(rule),
         Some(Err(reason)) => {
            broken += 1;
            app::warn(&format!(
               "text-replace: rule in line {} is skipped: {reason}",
               index + 1
            ));
         },
         None => {},
      }
   }
   STATE.with_borrow_mut(|state| state.rules = rules);
   broken
}

struct TextReplace;

#[velacord_sdk::plugin(
   options: Options,
   description: "Swaps words in your messages for others when you send them, following your own list of rules",
   version: "0.3.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for TextReplace {
   async fn start() -> Result<(), String> {
      load_rules(&Options::load());
      let hook = typing::follow(OUTGOING, Moment::Send)?;
      STATE.with_borrow_mut(|state| state.hook = Some(hook));
      Ok(())
   }

   fn before_send(_tag: u32, text: String, _place: Spot) -> Verdict {
      let replaced = STATE.with_borrow(|state| {
         state
            .rules
            .iter()
            .fold(text.clone(), |current, rule| rule.apply(&current))
      });
      if replaced == text {
         Verdict::Keep
      } else {
         Verdict::Swap(replaced)
      }
   }

   async fn changed(_key: OptionsKey, options: Options) {
      let broken = load_rules(&options);
      if broken > 0 {
         screen::toast(&format!("{broken} rule(s) have an invalid regex"));
      }
   }
}
