use std::cell::RefCell;

use velacord_sdk::{
   Message,
   Tree,
   Trouble,
   Verdict,
   app,
   data::mark,
   rest::{
      self,
      Endpoint,
      Method,
      Request,
      Route,
   },
   screen,
};

const NEW_MESSAGE: u32 = 1;

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "always",
      title = "Send every message silently",
      about = "Everything you send arrives without a sound or a popup",
      usual = false
   )]
   always: bool,
   #[option(
      key = "prefix",
      title = "Silent prefix",
      about = "Start a message with this to send only that one silently. It is taken out before sending. A space at the end counts. Leave it empty if you don't want a prefix",
      usual = "!s "
   )]
   prefix: String,
}

thread_local! {
   static INTERCEPTOR: RefCell<Option<rest::Watch>> = const { RefCell::new(None) };
}

fn without_prefix<'text>(content: &'text str, prefix: &str) -> Option<&'text str> {
   if prefix.is_empty() {
      return None;
   }
   content
      .strip_prefix(prefix)
      .filter(|rest| !rest.trim().is_empty())
}

fn silence(message: &Message, options: &Options) -> Result<(), Trouble> {
   let content = message.content().unwrap_or_default();
   let rest = without_prefix(&content, &options.prefix);
   if rest.is_none() && !options.always {
      return Ok(());
   }
   message.set_marks(message.marks() | mark::SILENT)?;
   match rest {
      Some(rest) => message.put_text("content", rest),
      None => Ok(()),
   }
}

struct SilentMessageToggle;

#[velacord_sdk::plugin(
   options: Options,
   description: "Sends a message without a notification when it starts with your short prefix, or does that for everything you write",
   version: "1.1.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for SilentMessageToggle {
   async fn start() -> Result<(), String> {
      let interceptor = rest::hold_requests(
         NEW_MESSAGE,
         &Route::to(Endpoint::Messages).only(Method::Post),
      );
      INTERCEPTOR.set(Some(interceptor));
      Ok(())
   }

   fn asked(_tag: u32, _request: Request, body: &Tree) -> Verdict {
      let options = Options::load();
      for message in body.messages() {
         if let Err(err) = silence(&message, &options) {
            app::warn(&format!(
               "silent-message-toggle: a message was not silenced: {}",
               err.name()
            ));
            screen::toast("This message could not be sent silently");
         }
      }
      Verdict::Keep
   }
}
