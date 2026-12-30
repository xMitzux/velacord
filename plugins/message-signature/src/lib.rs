use velacord_sdk::{
   Hold,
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

velacord_sdk::options! {
   signature = line,
      "Signature",
      "The text added to your messages, emojis work too";

   style = one_of Style {
      *Small "Small grey text below",
      Line "On a new line",
      Inline "Right after the text",
   },
      "Where it goes";

   scope = one_of Scope {
      *Everywhere "Everywhere",
      Dms "Only in direct messages",
      Servers "Not in DMs",
   },
      "Add it in";

   skip_short = switch(on),
      "Leave short replies alone",
      "No signature on very short messages like ok or lol";
}

velacord_sdk::memory! {
   OPTIONS: Option<Options>;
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
      typing::follow(0u32, Moment::Send).hold()?;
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
