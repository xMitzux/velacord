use std::{
   cell::RefCell,
   collections::{
      HashMap,
      HashSet,
      VecDeque,
   },
};

use velacord::plugin::{
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::{
      current_user,
      defer,
   },
   stores::find_message,
   ui::{
      Decorator,
      Piece,
      Rendered,
      decorate,
      toast,
   },
};
use velacord_sdk::{
   Decoration,
   Event,
};

const KEPT: usize = 4096;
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

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "prefix",
      title = "Tag start",
      description = "What comes before a tone tag, usually /",
      default = "/"
   )]
   prefix: String,
   #[setting(
      key = "custom",
      title = "Your own tags",
      description = "Extra tags and their meaning, like jk=joking; nf=not forced",
      default = ""
   )]
   custom: String,
   #[setting(
      key = "own",
      title = "Show on my own messages",
      description = "Also explain the tags in messages you send",
      default = false
   )]
   own: bool,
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
         let code = code.trim().trim_start_matches(options.prefix.trim()).to_lowercase();
         let text = text.trim();
         if !code.is_empty() && code.len() <= LONGEST_CODE && !text.is_empty() {
            meaning.insert(code, text.to_owned());
         }
      }
      let prefix = options.prefix.trim();
      Self {
         prefix: if prefix.is_empty() { "/".to_owned() } else { prefix.to_owned() },
         meaning,
         own: options.own,
      }
   }
}

#[derive(Default)]
struct State {
   found:     HashMap<u64, Vec<(String, String)>>,
   order:     VecDeque<u64>,
   pending:   HashSet<u64>,
   decorator: Option<Decorator>,
   updates:   Option<Subscription>,
   rules:     Option<Rules>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn with_rules<T>(read: impl FnOnce(&Rules) -> T) -> T {
   STATE.with_borrow_mut(|state| read(state.rules.get_or_insert_with(|| Rules::from(&Options::load()))))
}

fn ends_word(tail: &str) -> bool {
   let mut letters = tail.chars();
   match letters.next() {
      None => true,
      Some('.') => letters.next().is_none_or(char::is_whitespace),
      Some(letter) => letter.is_whitespace() || matches!(letter, ',' | '!' | '?' | ')' | ']' | '"' | '\'' | ':' | ';'),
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
         let boundary_before = previous.is_whitespace() || matches!(previous, '(' | '[' | '"' | '\'');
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
         before = rest[..at + rules.prefix.len()].chars().last().unwrap_or(' ');
         rest = &rest[at + rules.prefix.len()..];
      }
   }
   found
}

fn remember(id: u64, tags: Vec<(String, String)>) {
   STATE.with_borrow_mut(|state| {
      state.pending.remove(&id);
      if state.found.insert(id, tags).is_none() {
         state.order.push_back(id);
      }
      while state.order.len() > KEPT {
         if let Some(old) = state.order.pop_front() {
            state.found.remove(&old);
         }
      }
      if let Some(decorator) = state.decorator.as_ref() {
         decorator.invalidate(Some(id));
      }
   });
}

fn read(content: &str, author: Option<u64>) -> Vec<(String, String)> {
   with_rules(|rules| {
      if !rules.own && author.is_some() && author == current_user() {
         return Vec::new();
      }
      tags_in(content, rules)
   })
}

struct ToneIndicators;

#[velacord_sdk::plugin(
   grants: [gateway],
   settings: Options,
   description: "Explains tone tags like /j or /srs under the messages that use them",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for ToneIndicators {
   async fn init() -> Result<(), String> {
      let decorator = decorate(0, Decoration::MessageContent.name(), 0)
         .map_err(|_| "This Discord version has no room under messages for plugins".to_owned())?;
      let updates = subscribe(0, Event::MessageUpdate.name(), Filter {
         channel: None,
         guild:   None,
         author:  None,
      })
      .ok();
      STATE.with_borrow_mut(|state| {
         state.decorator = Some(decorator);
         state.updates = updates;
      });
      Ok(())
   }

   async fn gateway_event(_tag: u32, payload: &Payload) {
      let (Some(id), Some(content)) = (payload.id(), payload.content()) else {
         return;
      };
      remember(id, read(&content, payload.author()));
   }

   fn render(_tag: u32, id: u64) -> Option<Rendered> {
      let known = STATE.with_borrow(|state| state.found.get(&id).cloned());
      let Some(tags) = known else {
         if STATE.with_borrow_mut(|state| state.pending.insert(id)) {
            defer(0, id);
         }
         return None;
      };
      if tags.is_empty() {
         return None;
      }
      let text = tags
         .iter()
         .map(|(code, meaning)| format!("{code} {meaning}"))
         .collect::<Vec<_>>()
         .join(" · ");
      Some(Rendered {
         pieces: vec![Piece {
            text,
            color: Some(MUTED),
            icons: Vec::new(),
         }],
         tint:   None,
      })
   }

   async fn deferred(_tag: u32, id: u64) {
      let message = find_message(id).await;
      let author = message.as_ref().and_then(|message| message.author()).and_then(|author| author.id());
      let content = message.and_then(|message| message.content()).unwrap_or_default();
      remember(id, read(&content, author));
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      STATE.with_borrow_mut(|state| {
         state.rules = Some(Rules::from(&options));
         state.found.clear();
         state.order.clear();
         if let Some(decorator) = state.decorator.as_ref() {
            decorator.invalidate(None);
         }
      });
      toast("Saved");
   }
}
