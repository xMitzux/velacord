use std::cell::{
   Cell as Flag,
   RefCell,
};

use velacord_sdk::{
   Icon,
   Message,
   Trouble,
   app,
   commands::{
      self,
      Call,
      Command,
      Form,
   },
   events::{
      self,
      Event,
      Heard,
      Listener,
      Only,
   },
   menus::{
      self,
      Choice,
      Entry,
      Menu,
      Row,
   },
   screen,
   sound::{
      self,
      Speaker,
   },
};

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   ReadThis,
   Incoming,
   Hush,
}

#[derive(Clone, velacord_sdk::Options)]
struct Options {
   #[option(
      key = "dms",
      title = "Read new direct messages aloud",
      about = "Speaks every direct message you get as it arrives",
      usual = false
   )]
   dms:      bool,
   #[option(
      key = "mentions",
      title = "Read mentions aloud",
      about = "Speaks server messages that mention you",
      usual = false
   )]
   mentions: bool,
   #[option(key = "names", title = "Say who wrote it", usual = true)]
   names:    bool,
   #[option(
      key = "volume",
      title = "Voice volume",
      about = "From 0 to 100",
      usual = 80.0
   )]
   volume:   f64,
   #[option(
      key = "speed",
      title = "Speaking speed",
      about = "From -10 (slow) to 10 (fast)",
      usual = 0.0
   )]
   speed:    f64,
}

thread_local! {
   static OPTIONS: RefCell<Option<Options>> = const { RefCell::new(None) };
   static ACTION: RefCell<Option<Entry>> = const { RefCell::new(None) };
   static COMMAND: RefCell<Option<Command>> = const { RefCell::new(None) };
   static HOOKS: RefCell<Vec<Listener>> = const { RefCell::new(Vec::new()) };
   static WARNED: Flag<bool> = const { Flag::new(false) };
}

fn options() -> Options {
   OPTIONS.with_borrow_mut(|cached| cached.get_or_insert_with(Options::load).clone())
}

#[expect(
   clippy::cast_possible_truncation,
   clippy::cast_sign_loss,
   reason = "clamped to 0..=100 first"
)]
fn volume(options: &Options) -> u8 {
   if options.volume.is_finite() {
      options.volume.clamp(0.0, 100.0).round() as u8
   } else {
      80
   }
}

#[expect(clippy::cast_possible_truncation, reason = "clamped to -10..=10 first")]
fn rate(options: &Options) -> i8 {
   if options.speed.is_finite() {
      options.speed.clamp(-10.0, 10.0).round() as i8
   } else {
      0
   }
}

fn speakable(content: &str) -> String {
   let mut out = Vec::new();
   for word in content.split_whitespace() {
      let lower = word.to_ascii_lowercase();
      if lower.starts_with("http://") || lower.starts_with("https://") {
         if out.last() != Some(&"a link".to_owned()) {
            out.push("a link".to_owned());
         }
         continue;
      }
      if word.starts_with("<@") && word.ends_with('>') {
         out.push("someone".to_owned());
         continue;
      }
      if word.starts_with("<#") && word.ends_with('>') {
         out.push("a channel".to_owned());
         continue;
      }
      if (word.starts_with("<:") || word.starts_with("<a:")) && word.ends_with('>') {
         if let Some(name) = word.split(':').nth(1).filter(|name| !name.is_empty()) {
            out.push(name.replace('_', " "));
         }
         continue;
      }
      let plain = word
         .chars()
         .filter(|c| !matches!(c, '*' | '_' | '~' | '`' | '|' | '>'))
         .collect::<String>();
      if !plain.is_empty() {
         out.push(plain);
      }
   }
   out.join(" ")
}

fn author_name(message: &Message) -> String {
   message
      .at("author")
      .and_then(|author| {
         author
            .text("global_name")
            .filter(|name| !name.trim().is_empty())
            .or_else(|| author.text("username"))
      })
      .unwrap_or_else(|| "Someone".to_owned())
}

fn line_for(message: &Message, options: &Options) -> Option<String> {
   let text = speakable(&message.content().unwrap_or_default());
   let attached = !message.list("attachments").is_empty();
   let body = match (text.is_empty(), attached) {
      (false, _) => text,
      (true, true) => "sent a file".to_owned(),
      (true, false) => return None,
   };
   if options.names {
      Some(format!("{}: {body}", author_name(message)))
   } else {
      Some(body)
   }
}

async fn say(text: &str, options: &Options, asked: bool) {
   let voice = Speaker {
      loud: volume(options),
      pace: rate(options),
   };
   match sound::say(text.to_owned(), voice).await {
      Ok(()) => {},
      Err(Trouble::Busy) => {
         if asked {
            screen::toast("Still reading, try again in a moment");
         }
      },
      Err(err) => {
         app::warn(&format!("read-aloud: speak: {}", err.name()));
         if asked || !WARNED.replace(true) {
            screen::toast("Couldn't read this aloud on this computer");
         }
      },
   }
}

fn mentions_me(message: &Message, me: u64) -> bool {
   let tag = format!("<@{me}>");
   let nick = format!("<@!{me}>");
   let content = message.content().unwrap_or_default();
   content.contains(&tag)
      || content.contains(&nick)
      || message
         .at("mentions")
         .is_some_and(|list| list.items().iter().any(|user| user.id("id") == Some(me)))
}

async fn incoming(payload: &Heard) {
   let options = options();
   if !options.dms && !options.mentions {
      return;
   }
   let Some(message) = payload.message() else {
      return;
   };
   let Some(me) = app::me() else {
      return;
   };
   let author = message.at("author");
   if author.as_ref().and_then(|author| author.id("id")) == Some(me)
      || author
         .as_ref()
         .is_some_and(|author| author.truth("bot").unwrap_or(false))
   {
      return;
   }
   let direct = message.guild().is_none() && payload.guild().is_none();
   let wanted =
      (direct && options.dms) || (!direct && options.mentions && mentions_me(&message, me));
   if !wanted {
      return;
   }
   if let Some(line) = line_for(&message, &options) {
      say(&line, &options, false).await;
   }
}

struct ReadAloud;

#[velacord_sdk::plugin(
   tags: Hook,
   options: Options,
   description: "Reads messages aloud with your computer's voice, on request or as they arrive",
   version: "1.0.0",
   author: "Velacord",
   platform: "desktop",
)]
impl Plugin for ReadAloud {
   async fn start() -> Result<(), String> {
      let action = menus::add(Hook::ReadThis, Menu::Message, &Row {
         face:       Choice {
            label:  "Read aloud".to_owned(),
            icon:   Some(Icon::Named("ChatSpeak".to_owned())),
            danger: false,
         },
         order:      0,
         asks_first: true,
         children:   Vec::new(),
      })?;
      ACTION.set(Some(action));
      match commands::add(
         Hook::Hush,
         "stop-reading",
         "Stop reading messages aloud",
         None,
         &Form::Words,
      ) {
         Ok(command) => COMMAND.set(Some(command)),
         Err(err) => app::note(&format!("read-aloud: no stop command: {}", err.name())),
      }
      let all = Only::ALL;
      match events::listen(Hook::Incoming, Event::MessageCreate, all) {
         Ok(hook) => HOOKS.set(vec![hook]),
         Err(err) => {
            app::note(&format!(
               "read-aloud: new messages not followed: {}",
               err.name()
            ))
         },
      }
      Ok(())
   }

   fn message_fits(_tag: Hook, message: &Message) -> bool {
      message
         .content()
         .is_some_and(|text| !text.trim().is_empty())
         || !message.list("attachments").is_empty()
   }

   async fn message_chosen(_tag: Hook, _child: Option<u32>, message: &Message) {
      let options = options();
      match line_for(message, &options) {
         Some(line) => say(&line, &options, true).await,
         None => screen::toast("There's nothing to read in this message"),
      }
   }

   async fn run(_tag: Hook, _call: Call) -> commands::Answer {
      sound::hush();
      screen::toast("Stopped reading");
      commands::Answer::Nothing
   }

   async fn heard(_tag: Hook, payload: &Heard) {
      incoming(payload).await;
   }

   async fn changed(_key: OptionsKey, options: Options) {
      OPTIONS.set(Some(options));
   }
}
