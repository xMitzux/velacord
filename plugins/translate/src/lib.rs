mod google;
mod kagi;
mod web;

use std::{
   cell::RefCell,
   collections::{
      BTreeSet,
      HashMap,
      HashSet,
      VecDeque,
   },
};

use velacord::plugin::{
   entities::Message,
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   log::{
      Level,
      write,
   },
   types::Icon,
   ui::{
      Action,
      Choice,
      Decorator,
      MessageAction,
      Piece,
      Rendered,
      add_message_action,
      decorate,
   },
};
use velacord_sdk::{
   Decoration,
   Event,
};

const MOST_NOTES: usize = 2000;
const DEFAULT_TARGET: &str = "en";
const WORKING: &str = "Translating...";
const FAILED: &str = "Couldn't translate this message right now. Try again later.";
const BAD_TOKEN: &str = "Kagi didn't accept your session token. Check it in the settings of Translate.";

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Row,
   Note,
   Listed,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Choice)]
enum Service {
   #[choice(value = "google", label = "Google Translate")]
   Google,
   #[choice(value = "kagi", label = "Kagi, standard quality")]
   Kagi,
   #[choice(value = "kagi-best", label = "Kagi, best quality (about 10x the usage)")]
   KagiBest,
}

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "channels",
      title = "Channels to translate",
      description = "New messages in these channels are translated without a click. Put in channel IDs with commas between them",
      default = ""
   )]
   channels:   String,
   #[setting(
      key = "target",
      title = "Target language",
      description = "The language you want to read, as a short code like en, de or fr",
      default = "en"
   )]
   target:     String,
   #[setting(
      key = "service",
      title = "Service",
      description = "Who translates. Kagi needs an account and the session token below",
      default = Service::Google
   )]
   service:    Service,
   #[setting(
      key = "kagiToken",
      title = "Kagi session token",
      description = "Copy the Session Link in kagi.com/settings/user_details and put its token here",
      default = "",
      secret
   )]
   kagi_token: String,
}

impl Options {
   fn target(&self) -> &str {
      match self.target.trim() {
         "" => DEFAULT_TARGET,
         code => code,
      }
   }
}

struct Language {
   code: String,
   name: Option<String>,
}

struct Translated {
   text:     String,
   language: Option<Language>,
}

enum Reading {
   Foreign(String),
   AlreadyIn(String),
}

#[derive(Default)]
struct State {
   notes:     HashMap<u64, String>,
   order:     VecDeque<u64>,
   busy:      HashSet<u64>,
   row:       Option<Action>,
   decorator: Option<Decorator>,
   listed:    Vec<Subscription>,
}

impl State {
   fn note(&mut self, message: u64, text: String) {
      if self.notes.insert(message, text).is_none() {
         self.order.push_back(message);
      }
      if self.order.len() > MOST_NOTES
         && let Some(oldest) = self.order.pop_front()
      {
         self.notes.remove(&oldest);
      }
      if let Some(decorator) = &self.decorator {
         decorator.invalidate(Some(message));
      }
   }
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn note(message: u64, text: &str) {
   STATE.with_borrow_mut(|state| state.note(message, text.to_owned()));
}

fn start(message: u64) -> bool {
   STATE.with_borrow_mut(|state| state.busy.insert(message))
}

fn finish(message: u64) {
   STATE.with_borrow_mut(|state| state.busy.remove(&message));
}

fn text_of(message: &Message) -> Option<String> {
   message.content().filter(|text| !text.trim().is_empty())
}

fn same_language(left: &str, right: &str) -> bool {
   let (left, right) = (left.to_ascii_lowercase(), right.to_ascii_lowercase());
   if left == right {
      return true;
   }
   match (left.split_once('-'), right.split_once('-')) {
      (Some((base, _)), None) => base == right,
      (None, Some((base, _))) => base == left,
      _ => false,
   }
}

async fn ask_google(text: &str, target: &str) -> Result<Translated, &'static str> {
   google::translate(text, target).await.map_err(|reason| {
      write(Level::Warn, &format!("translate: {reason}"));
      FAILED
   })
}

async fn ask_service(text: &str, options: &Options) -> Result<Translated, &'static str> {
   let quality = match options.service {
      Service::Google => return ask_google(text, options.target()).await,
      Service::Kagi => kagi::Quality::Standard,
      Service::KagiBest => kagi::Quality::Best,
   };
   match kagi::translate(text, options.target(), &options.kagi_token, quality).await {
      Ok(translated) => Ok(translated),
      Err(kagi::Problem::NoToken) => {
         write(Level::Info, "translate: there is no Kagi session token, Google translates instead");
         ask_google(text, options.target()).await
      },
      Err(kagi::Problem::LimitReached) => {
         write(Level::Info, "translate: the Kagi limit is reached, Google translates instead");
         ask_google(text, options.target()).await
      },
      Err(kagi::Problem::TokenRefused) => {
         write(Level::Warn, "translate: Kagi refused the session token");
         Err(BAD_TOKEN)
      },
      Err(kagi::Problem::Failed(reason)) => {
         write(Level::Warn, &format!("translate: {reason}"));
         Err(FAILED)
      },
   }
}

async fn read_message(text: &str) -> Result<Reading, &'static str> {
   let options = Options::load();
   let translated = ask_service(text, &options).await?;
   let Some(language) = translated.language else {
      return Ok(Reading::Foreign(translated.text));
   };
   let already_there = same_language(&language.code, options.target());
   let name = match language.name {
      Some(name) => name,
      None => google::language_name(&language.code).await,
   };
   if already_there {
      Ok(Reading::AlreadyIn(name))
   } else {
      Ok(Reading::Foreign(format!("{} ({name})", translated.text)))
   }
}

fn listen(options: &Options) {
   let channels = options
      .channels
      .split(|letter: char| !letter.is_ascii_digit())
      .filter_map(|id| id.parse::<u64>().ok())
      .collect::<BTreeSet<_>>();
   let mut listed = Vec::new();
   for channel in channels {
      let only_here = Filter {
         channel: Some(channel),
         guild:   None,
         author:  None,
      };
      match subscribe(Hook::Listed.into(), Event::MessageCreate.name(), only_here) {
         Ok(subscription) => listed.push(subscription),
         Err(err) => {
            write(Level::Warn, &format!("translate: new messages in {channel} are not translated: {}", err.name()));
         },
      }
   }
   STATE.with_borrow_mut(|state| state.listed = listed);
}

struct Translate;

#[velacord_sdk::plugin(
   settings: Options,
   tags: Hook,
   grants: [gateway, http],
   description: "Shows a translation under a message, when you ask for it in the message menu or for every new message in channels you list",
   warning: "Sends the text of a message to Google or Kagi when you translate it. In channels you list, every new message is sent by itself, yours too. If Kagi has no token or its limit is reached, the text goes to Google. Google is asked with a key that is built into the plugin, not with your Google account",
   version: "0.3.5",
   author: "Velacord",
)]
impl Plugin for Translate {
   async fn init() -> Result<(), String> {
      let decorator = decorate(Hook::Note.into(), Decoration::MessageContent.name(), 0)?;
      let row = add_message_action(Hook::Row.into(), &MessageAction {
         row:         Choice {
            label:  "Translate".to_owned(),
            icon:   Some(Icon::Mana("Language".to_owned())),
            danger: false,
         },
         priority:    0,
         conditional: true,
         children:    Vec::new(),
      })?;
      STATE.with_borrow_mut(|state| {
         state.decorator = Some(decorator);
         state.row = Some(row);
      });
      listen(&Options::load());
      Ok(())
   }

   fn action_visible(_tag: Hook, message: &Message) -> bool {
      text_of(message).is_some()
   }

   async fn message_action(_tag: Hook, _child: Option<u32>, message: &Message) {
      let (Some(id), Some(text)) = (message.id(), text_of(message)) else {
         return;
      };
      if !start(id) {
         return;
      }
      note(id, WORKING);
      match read_message(&text).await {
         Ok(Reading::Foreign(translation)) => note(id, &translation),
         Ok(Reading::AlreadyIn(language)) => note(id, &format!("Already in {language}")),
         Err(explanation) => note(id, explanation),
      }
      finish(id);
   }

   async fn gateway_event(_tag: Hook, payload: &Payload) {
      let Some(message) = payload.message() else {
         return;
      };
      let (Some(id), Some(text)) = (message.id(), text_of(&message)) else {
         return;
      };
      let known = STATE.with_borrow(|state| state.notes.contains_key(&id));
      if known || !start(id) {
         return;
      }
      if let Ok(Reading::Foreign(translation)) = read_message(&text).await {
         note(id, &translation);
      }
      finish(id);
   }

   fn render(_tag: Hook, id: u64) -> Option<Rendered> {
      let text = STATE.with_borrow(|state| state.notes.get(&id).cloned())?;
      Some(Rendered {
         pieces: vec![Piece {
            text,
            color: None,
            icons: Vec::new(),
         }],
         tint:   None,
      })
   }

   async fn setting_changed(key: OptionsKey, options: Options) {
      if key == OptionsKey::Channels {
         listen(&options);
      }
   }
}
