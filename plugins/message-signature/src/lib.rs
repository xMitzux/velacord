use std::cell::RefCell;

use velacord_sdk::{
   Spot,
   Verdict,
   screen,
   typing::{
      self,
      Moment,
   },
};

const LONGEST_MESSAGE: usize = 2000;
const SHORT_MESSAGE: usize = 12;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Offers)]
enum Style {
   #[offer(value = "small", label = "Small grey text below")]
   Small,
   #[offer(value = "line", label = "On a new line")]
   Line,
   #[offer(value = "inline", label = "Right after the text")]
   Inline,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Offers)]
enum Scope {
   #[offer(value = "everywhere", label = "Everywhere")]
   Everywhere,
   #[offer(value = "dms", label = "Only in direct messages")]
   Dms,
   #[offer(value = "servers", label = "Only in servers")]
   Servers,
}

#[derive(Clone, velacord_sdk::Options)]
struct Options {
   #[option(
      key = "signature",
      title = "Signature",
      about = "The text added to your messages, emojis work too",
      usual = ""
   )]
   signature:  String,
   #[option(key = "style", title = "Where it goes", usual = Style::Small)]
   style:      Style,
   #[option(key = "scope", title = "Add it in", usual = Scope::Everywhere)]
   scope:      Scope,
   #[option(
      key = "skipShort",
      title = "Leave short replies alone",
      about = "No signature on very short messages like ok or lol",
      usual = true
   )]
   skip_short: bool,
}

thread_local! {
   static OPTIONS: RefCell<Option<Options>> = const { RefCell::new(None) };
   static HOOK: RefCell<Option<typing::Watch>> = const { RefCell::new(None) };
}

fn options() -> Options {
   OPTIONS.with_borrow_mut(|cached| cached.get_or_insert_with(Options::load).clone())
}

fn signed(text: &str, options: &Options, place: &Spot) -> Option<String> {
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
   options: Options,
   description: "Adds a signature of your choice to the messages you send, as small text below or on the same line",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for MessageSignature {
   async fn start() -> Result<(), String> {
      HOOK.set(Some(typing::follow(0u32, Moment::Send)?));
      Ok(())
   }

   fn before_send(_tag: u32, text: String, place: Spot) -> Verdict {
      match signed(&text, &options(), &place) {
         Some(result) => Verdict::Swap(result),
         None => Verdict::Keep,
      }
   }

   async fn changed(_key: OptionsKey, options: Options) {
      if options.signature.trim().is_empty() {
         screen::toast("Type a signature to start signing your messages");
      }
      OPTIONS.set(Some(options));
   }
}
