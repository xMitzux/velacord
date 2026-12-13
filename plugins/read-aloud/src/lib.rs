use std::cell::{
   Cell as Flag,
   RefCell,
};

use velacord::plugin::{
   audio::{
      AudioError,
      Voice,
      speak,
      stop,
   },
   commands::{
      Command,
      Outcome,
      register,
   },
   entities::Message,
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::current_user,
   log::{
      Level,
      write,
   },
   types::{
      Icon,
      Place,
   },
   ui::{
      Action,
      Choice,
      MessageAction,
      add_message_action,
      toast,
   },
};
use velacord_sdk::Event;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   ReadThis,
   Incoming,
   Hush,
}

#[derive(Clone, velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "dms",
      title = "Read new direct messages aloud",
      description = "Speaks every direct message you get as it arrives",
      default = false
   )]
   dms:      bool,
   #[setting(
      key = "mentions",
      title = "Read mentions aloud",
      description = "Speaks server messages that mention you",
      default = false
   )]
   mentions: bool,
   #[setting(key = "names", title = "Say who wrote it", default = true)]
   names:    bool,
   #[setting(
      key = "volume",
      title = "Voice volume",
      description = "From 0 to 100",
      default = 80.0
   )]
   volume:   f64,
   #[setting(
      key = "speed",
      title = "Speaking speed",
      description = "From -10 (slow) to 10 (fast)",
      default = 0.0
   )]
   speed:    f64,
}

thread_local! {
   static OPTIONS: RefCell<Option<Options>> = const { RefCell::new(None) };
   static ACTION: RefCell<Option<Action>> = const { RefCell::new(None) };
   static COMMAND: RefCell<Option<Command>> = const { RefCell::new(None) };
   static HOOKS: RefCell<Vec<Subscription>> = const { RefCell::new(Vec::new()) };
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
      .json()
      .get("author")
      .and_then(|author| {
         author
            .get("global_name")
            .and_then(|name| name.text())
            .filter(|name| !name.trim().is_empty())
            .or_else(|| author.get("username").and_then(|name| name.text()))
      })
      .unwrap_or_else(|| "Someone".to_owned())
}

fn line_for(message: &Message, options: &Options) -> Option<String> {
   let text = speakable(&message.content().unwrap_or_default());
   let attached = !message.attachments().is_empty();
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
   let voice = Voice {
      volume: volume(options),
      rate:   rate(options),
   };
   match speak(text.to_owned(), voice).await {
      Ok(()) => {},
      Err(AudioError::Busy) => {
         if asked {
            toast("Still reading, try again in a moment");
         }
      },
      Err(err) => {
         write(Level::Warn, &format!("read-aloud: speak: {}", err.name()));
         if asked || !WARNED.replace(true) {
            toast("Couldn't read this aloud on this computer");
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
      || message.json().get("mentions").is_some_and(|list| {
         list
            .items()
            .iter()
            .any(|user| user.get("id").and_then(|id| id.unsigned()) == Some(me))
      })
}

async fn incoming(payload: &Payload) {
   let options = options();
   if !options.dms && !options.mentions {
      return;
   }
   let Some(message) = payload.message() else {
      return;
   };
   let Some(me) = current_user() else {
      return;
   };
   let author = message.author();
   if author.as_ref().and_then(|author| author.id()) == Some(me)
      || author.as_ref().is_some_and(|author| author.bot())
   {
      return;
   }
   let direct = message.guild().is_none() && payload.guild().is_none();
   let wanted = (direct && options.dms) || (!direct && options.mentions && mentions_me(&message, me));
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
   grants: [gateway, audio],
   settings: Options,
   description: "Reads messages aloud with your computer's voice, on request or as they arrive",
   version: "1.0.0",
   author: "Velacord",
   platform: "desktop",
)]
impl Plugin for ReadAloud {
   async fn init() -> Result<(), String> {
      let action = add_message_action(Hook::ReadThis.into(), &MessageAction {
         row:         Choice {
            label:  "Read aloud".to_owned(),
            icon:   Some(Icon::Mana("ChatSpeak".to_owned())),
            danger: false,
         },
         priority:    0,
         conditional: true,
         children:    Vec::new(),
      })?;
      ACTION.set(Some(action));
      match register(Hook::Hush.into(), "stop-reading", "Stop reading messages aloud", None) {
         Ok(command) => COMMAND.set(Some(command)),
         Err(err) => write(Level::Info, &format!("read-aloud: no stop command: {}", err.name())),
      }
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      match subscribe(Hook::Incoming.into(), Event::MessageCreate.name(), all) {
         Ok(hook) => HOOKS.set(vec![hook]),
         Err(err) => write(Level::Info, &format!("read-aloud: new messages not followed: {}", err.name())),
      }
      Ok(())
   }

   fn action_visible(_tag: Hook, message: &Message) -> bool {
      message.content().is_some_and(|text| !text.trim().is_empty())
         || !message.attachments().is_empty()
   }

   async fn message_action(_tag: Hook, _child: Option<u32>, message: &Message) {
      let options = options();
      match line_for(message, &options) {
         Some(line) => say(&line, &options, true).await,
         None => toast("There's nothing to read in this message"),
      }
   }

   async fn command(_tag: Hook, _args: String, _place: Place) -> Outcome {
      stop();
      toast("Stopped reading");
      Outcome::None
   }

   async fn gateway_event(_tag: Hook, payload: &Payload) {
      incoming(payload).await;
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      OPTIONS.set(Some(options));
   }
}
