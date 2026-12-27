use std::cell::RefCell;

use exports::velacord::plugin::discord_write_handler::RequestVerdict;
use velacord::plugin::{
   discord::{
      Interceptor,
      Method,
      Request,
      Route,
   },
   discord_write::intercept_requests,
   entities::{
      Body,
      EditError,
      Message,
      MessageFlags,
   },
   log::{
      Level,
      write,
   },
   ui::toast,
};
use velacord_sdk::Api;

const NEW_MESSAGE: u32 = 1;

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "always",
      title = "Send every message silently",
      description = "Everything you send arrives without a sound or a popup",
      default = false
   )]
   always: bool,
   #[setting(
      key = "prefix",
      title = "Silent prefix",
      description = "Start a message with this to send only that one silently. It is taken out before sending. A space at the end counts. Leave it empty if you don't want a prefix",
      default = "!s "
   )]
   prefix: String,
}

thread_local! {
   static INTERCEPTOR: RefCell<Option<Interceptor>> = const { RefCell::new(None) };
}

fn without_prefix<'text>(content: &'text str, prefix: &str) -> Option<&'text str> {
   if prefix.is_empty() {
      return None;
   }
   content
      .strip_prefix(prefix)
      .filter(|rest| !rest.trim().is_empty())
}

fn silence(message: &Message, options: &Options) -> Result<(), EditError> {
   let content = message.content().unwrap_or_default();
   let rest = without_prefix(&content, &options.prefix);
   if rest.is_none() && !options.always {
      return Ok(());
   }
   message.set_flags(message.flags() | MessageFlags::SUPPRESS_NOTIFICATIONS)?;
   match rest {
      Some(rest) => message.set_content(rest),
      None => Ok(()),
   }
}

struct SilentMessageToggle;

#[velacord_sdk::plugin(
   settings: Options,
   grants: [discord_write, messages],
   description: "Sends a message without a notification when it starts with your short prefix, or does that for everything you write",
   version: "1.1.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for SilentMessageToggle {
   async fn init() -> Result<(), String> {
      let interceptor = intercept_requests(NEW_MESSAGE, &Route {
         method:   Some(Method::Post),
         endpoint: Api::Messages.into(),
      });
      INTERCEPTOR.set(Some(interceptor));
      Ok(())
   }

   fn discord_request(_tag: u32, _request: Request, body: &Body) -> RequestVerdict {
      let options = Options::load();
      for message in body.messages() {
         if let Err(err) = silence(&message, &options) {
            write(Level::Warn, &format!("silent-message-toggle: a message was not silenced: {}", err.name()));
            toast("This message could not be sent silently");
         }
      }
      RequestVerdict::Keep
   }
}
