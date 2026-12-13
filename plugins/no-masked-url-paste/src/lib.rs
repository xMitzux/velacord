use std::cell::RefCell;

use exports::velacord::plugin::composer_handler::PasteVerdict;
use velacord::plugin::{
   composer::{
      PasteHook,
      hook_paste,
   },
   log::{
      Level,
      write,
   },
   types::Place,
};

const MOST_URL_CHARS: usize = 4000;

thread_local! {
   static HOOK: RefCell<Option<PasteHook>> = const { RefCell::new(None) };
}

fn plain_link(text: &str) -> bool {
   let link = text.trim();
   let lower = link.to_ascii_lowercase();
   (lower.starts_with("https://") || lower.starts_with("http://"))
      && link.len() <= MOST_URL_CHARS
      && !link.chars().any(char::is_whitespace)
}

struct NoMaskedUrlPaste;

#[velacord_sdk::plugin(
   platform: "desktop",
   grants: [messages],
   description: "Pasting a link while text is selected pastes the plain link instead of a masked link",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for NoMaskedUrlPaste {
   async fn init() -> Result<(), String> {
      match hook_paste(0) {
         Ok(hook) => HOOK.set(Some(hook)),
         Err(err) => write(Level::Info, &format!("no paste hook in this build: {}", err.name())),
      }
      Ok(())
   }

   fn composer_paste(_tag: u32, text: String, _place: Place) -> PasteVerdict {
      if plain_link(&text) {
         PasteVerdict::Replace(text)
      } else {
         PasteVerdict::Keep
      }
   }
}
