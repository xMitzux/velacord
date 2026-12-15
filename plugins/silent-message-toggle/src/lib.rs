use std::cell::{
   Cell,
   RefCell,
};

use exports::velacord::plugin::{
   discord_write_handler,
   messages_handler,
};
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
      MessageFlags,
   },
   log::{
      Level,
      write,
   },
   messages::{
      SendHook,
      hook_send,
   },
   types::Place,
};
use velacord_sdk::Api;

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "always",
      title = "Send every message silently",
      description = "Nobody gets a notification or a sound, like @silent",
      default = false
   )]
   always: bool,
   #[setting(
      key = "prefix",
      title = "Silent prefix",
      description = "A message starting with this goes out silently, without the prefix. Empty \
                     turns it off",
      default = "!s "
   )]
   prefix: String,
}

thread_local! {
   static NEXT_SILENT: Cell<bool> = const { Cell::new(false) };
   static HOOKS: RefCell<Vec<Interceptor>> = const { RefCell::new(Vec::new()) };
   static SEND: RefCell<Option<SendHook>> = const { RefCell::new(None) };
}

struct Toggle;

impl Toggle {
   fn new() -> Self {
      Self
   }

   fn strip_prefix(&self, options: &Options, text: &str) -> Option<String> {
      if options.prefix.is_empty() || !text.starts_with(&options.prefix) {
         return None;
      }
      let rest = text[options.prefix.len()..].to_owned();
      if rest.trim().is_empty() {
         return None;
      }
      NEXT_SILENT.with(|cell| cell.set(true));
      Some(rest)
   }

   fn silent(&self, options: &Options) -> bool {
      options.always || NEXT_SILENT.with(|cell| cell.replace(false))
   }
}

struct SilentMessageToggle;

#[velacord_sdk::plugin(settings: Options, grants: [discord_write, messages], description: "Sends every message silently, or only the ones that start with your own short prefix, without typing @silent", version: "1.1.1", author: "Velacord", enabled: false)]
impl Plugin for SilentMessageToggle {
   async fn init() -> Result<(), String> {
      let hook = intercept_requests(0, &Route {
         method:   Some(Method::Post),
         endpoint: Api::Messages.into(),
      });
      let send = hook_send(0);
      HOOKS.set(vec![hook]);
      SEND.set(Some(send));
      Ok(())
   }

   fn send(_tag: u32, text: String, _place: Place) -> messages_handler::Verdict {
      let toggle = Toggle::new();
      let options = Options::load();
      let Some(rest) = toggle.strip_prefix(&options, &text) else {
         return messages_handler::Verdict::Keep;
      };
      messages_handler::Verdict::Replace(rest)
   }

   fn discord_request(
      _tag: u32,
      _request: Request,
      body: &Body,
   ) -> discord_write_handler::RequestVerdict {
      let toggle = Toggle::new();
      let options = Options::load();
      if !toggle.silent(&options) {
         return discord_write_handler::RequestVerdict::Keep;
      }
      for message in body.messages() {
         if let Err(err) = message.set_flags(message.flags() | MessageFlags::SUPPRESS_NOTIFICATIONS) {
            write(Level::Warn, &format!("silent-message-toggle: making a message silent: {err:?}"));
         }
      }
      discord_write_handler::RequestVerdict::Keep
   }
}
