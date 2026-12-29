use std::cell::RefCell;

use velacord_sdk::{
   Spot,
   Verdict,
   app,
   typing::{
      self,
      Moment,
   },
};

const MOST_URL_CHARS: usize = 4000;

thread_local! {
   static HOOK: RefCell<Option<typing::Watch>> = const { RefCell::new(None) };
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
   description: "Pasting a link while text is selected pastes the plain link instead of a masked link",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for NoMaskedUrlPaste {
   async fn start() -> Result<(), String> {
      match typing::follow(0u32, Moment::Paste) {
         Ok(hook) => HOOK.set(Some(hook)),
         Err(err) => app::note(&format!("no paste hook in this build: {}", err.name())),
      }
      Ok(())
   }

   fn before_paste(_tag: u32, text: String, _place: Spot) -> Verdict {
      if plain_link(&text) {
         Verdict::Swap(text)
      } else {
         Verdict::Keep
      }
   }
}
