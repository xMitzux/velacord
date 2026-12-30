mod google;
mod kagi;
mod web;

use std::collections::{
   BTreeSet,
   HashSet,
};

use velacord_sdk::{
   Hold,
   Message,
   app,
   events,
   events::{
      Event,
      Heard,
      Listener,
      Only,
   },
   marks::{
      Drawing,
      Notes,
      Place,
   },
   menus,
   menus::{
      Menu,
      Row,
   },
};

const DEFAULT_TARGET: &str = "en";
const WORKING: &str = "Translating...";
const FAILED: &str = "Couldn't translate this message right now. Try again later.";
const BAD_TOKEN: &str =
   "Kagi didn't accept your session token. Check it in the settings of Translate.";

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Row,
   Note,
   Listed,
}

velacord_sdk::options! {
   channels = line,
      "Channels to translate",
      "New messages in these channels are translated without a click. Put in channel IDs with commas between them";

   target = line("en"),
      "Target language",
      "The language you want to read, as a short code like en, de or fr";

   service = one_of Service {
      *Google "Google Translate",
      Kagi "Kagi, normal quality",
      KagiBest "Kagi, higher quality (uses about 10 times as much)",
   },
      "Service",
      "Who translates. Kagi needs an account and the session token below";

   kagi_token = secret,
      "Your session token from Kagi",
      "Copy the Session Link in kagi.com/settings/user_details and put its token here";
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
   notes:  Notes<String>,
   busy:   HashSet<u64>,
   listed: Vec<Listener>,
}

velacord_sdk::memory! {
   STATE: State;
}

fn note(message: u64, text: &str) {
   STATE.with_borrow_mut(|state| state.notes.set(message, Some(text.to_owned())));
}

fn start(message: u64) -> bool {
   STATE.with_borrow_mut(|state| state.busy.insert(message))
}

fn finish(message: u64) {
   STATE.with_borrow_mut(|state| state.busy.remove(&message));
}

fn its_text(message: &Message) -> Option<String> {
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
      app::warn(&format!("translate: {reason}"));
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
         app::note("translate: there is no Kagi session token, Google translates instead");
         ask_google(text, options.target()).await
      },
      Err(kagi::Problem::LimitReached) => {
         app::note("translate: the Kagi limit is reached, Google translates instead");
         ask_google(text, options.target()).await
      },
      Err(kagi::Problem::TokenRefused) => {
         app::warn("translate: Kagi doesn't take this session token");
         Err(BAD_TOKEN)
      },
      Err(kagi::Problem::Failed(reason)) => {
         app::warn(&format!("translate: {reason}"));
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
      None => google::name_of_language(&language.code).await,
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
   let listed = channels
      .into_iter()
      .filter_map(|channel| {
         events::listen(
            Hook::Listed,
            Event::MessageCreate,
            Only::in_channel(channel),
         )
         .noted(&format!("what's new in {channel} stays as it is"))
      })
      .collect();
   STATE.with_borrow_mut(|state| state.listed = listed);
}

struct Translate;

#[velacord_sdk::plugin(
   options: Options,
   tags: Hook,
   description: "Shows a translation under a message, when you ask for it in the message menu or for every new message in channels you list",
   warning: "Sends the text of a message to Google or Kagi when you translate it. In channels you list, every new message is sent by itself, yours too. If Kagi has no token or its limit is reached, the text goes to Google. Google is asked with a key that is built into the plugin, not with your Google account",
   version: "0.3.5",
   author: "Velacord",
)]
impl Plugin for Translate {
   async fn start() -> Result<(), String> {
      STATE.with_borrow_mut(|state| state.notes.draws_at(Hook::Note, Place::MessageContent, 0))?;
      menus::add(
         Hook::Row,
         Menu::Message,
         &Row::new("Translate", "Language").asking(),
      )
      .hold()?;
      listen(&Options::load());
      Ok(())
   }

   fn message_fits(_tag: Hook, message: &Message) -> bool {
      its_text(message).is_some()
   }

   async fn message_chosen(_tag: Hook, _child: Option<u32>, message: &Message) {
      let (Some(id), Some(text)) = (message.id("id"), its_text(message)) else {
         return;
      };
      if !start(id) {
         return;
      }
      note(id, WORKING);
      match read_message(&text).await {
         Ok(Reading::Foreign(translation)) => note(id, &translation),
         Ok(Reading::AlreadyIn(language)) => note(id, &format!("This is {language} already")),
         Err(explanation) => note(id, explanation),
      }
      finish(id);
   }

   async fn heard(_tag: Hook, payload: &Heard) {
      let Some(message) = payload.message() else {
         return;
      };
      let (Some(id), Some(text)) = (message.id("id"), its_text(&message)) else {
         return;
      };
      let known = STATE.with_borrow(|state| state.notes.known(id).is_some());
      if known || !start(id) {
         return;
      }
      if let Ok(Reading::Foreign(translation)) = read_message(&text).await {
         note(id, &translation);
      }
      finish(id);
   }

   fn draw(_tag: Hook, id: u64) -> Option<Drawing> {
      let text = STATE.with_borrow(|state| state.notes.known(id).cloned())?;
      Some(Drawing::words(text, None))
   }

   async fn changed(key: OptionsKey, options: Options) {
      if key == OptionsKey::Channels {
         listen(&options);
      }
   }
}
