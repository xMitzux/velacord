use std::cell::RefCell;

use exports::velacord::plugin::messages_handler::Verdict;
use velacord::plugin::{
   messages::{
      SendHook,
      hook_send,
   },
   types::Place,
   ui::toast,
};

const LONGEST_MESSAGE: usize = 2000;
const SHORT_MESSAGE: usize = 12;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Choice)]
enum Style {
   #[choice(value = "small", label = "Small grey text below")]
   Small,
   #[choice(value = "line", label = "On a new line")]
   Line,
   #[choice(value = "inline", label = "Right after the text")]
   Inline,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Choice)]
enum Scope {
   #[choice(value = "everywhere", label = "Everywhere")]
   Everywhere,
   #[choice(value = "dms", label = "Only in direct messages")]
   Dms,
   #[choice(value = "servers", label = "Only in servers")]
   Servers,
}

#[derive(Clone, velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "signature",
      title = "Signature",
      description = "The text added to your messages, emojis work too",
      default = ""
   )]
   signature: String,
   #[setting(key = "style", title = "Where it goes", default = Style::Small)]
   style:     Style,
   #[setting(key = "scope", title = "Add it in", default = Scope::Everywhere)]
   scope:     Scope,
   #[setting(
      key = "skipShort",
      title = "Leave short replies alone",
      description = "No signature on very short messages like ok or lol",
      default = true
   )]
   skip_short: bool,
}

thread_local! {
   static OPTIONS: RefCell<Option<Options>> = const { RefCell::new(None) };
   static HOOK: RefCell<Option<SendHook>> = const { RefCell::new(None) };
}

fn options() -> Options {
   OPTIONS.with_borrow_mut(|cached| cached.get_or_insert_with(Options::load).clone())
}

fn signed(text: &str, options: &Options, place: &Place) -> Option<String> {
   let signature = options.signature.trim();
   if signature.is_empty() || text.trim().is_empty() || text.starts_with('/') {
      return None;
   }
   let in_dm = place.guild.is_none();
   match options.scope {
      Scope::Dms if !in_dm => return None,
      Scope::Servers if in_dm => return None,
      _ => {},
   }
   if options.skip_short && text.trim().chars().count() < SHORT_MESSAGE {
      return None;
   }
   if text.trim_end().ends_with(signature) {
      return None;
   }
   let body = text.trim_end();
   let result = match options.style {
      Style::Small => format!("{body}\n-# {signature}"),
      Style::Line => format!("{body}\n{signature}"),
      Style::Inline => format!("{body} {signature}"),
   };
   (result.chars().count() <= LONGEST_MESSAGE).then_some(result)
}

struct MessageSignature;

#[velacord_sdk::plugin(
   grants: [messages],
   settings: Options,
   description: "Adds a signature of your choice to the messages you send, as small text below or on the same line",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for MessageSignature {
   async fn init() -> Result<(), String> {
      HOOK.set(Some(hook_send(0)));
      Ok(())
   }

   fn send(_tag: u32, text: String, place: Place) -> Verdict {
      match signed(&text, &options(), &place) {
         Some(result) => Verdict::Replace(result),
         None => Verdict::Keep,
      }
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      if options.signature.trim().is_empty() {
         toast("Type a signature to start signing your messages");
      }
      OPTIONS.set(Some(options));
   }
}
