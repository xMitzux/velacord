use std::cell::{
   Cell,
   RefCell,
};

use velacord_sdk::{
   app,
   chat,
   screen::{
      self,
   },
};

const JOIN: u32 = 1;
const SHORTEST_MS: f64 = 1.0;
const LONGEST_MS: f64 = 5_000.0;

#[derive(Clone, Copy)]
struct FirstClick {
   channel: u64,
   at:      u64,
}

thread_local! {
   static HOOK: RefCell<Option<chat::Watch>> = const { RefCell::new(None) };
   static FIRST: Cell<Option<FirstClick>> = const { Cell::new(None) };
}

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "windowMs",
      title = "Double-click window (ms)",
      about = "How far apart your two clicks may be, in milliseconds. 1000 is one second, 5000 is the most",
      usual = 500.0
   )]
   window_ms: f64,
   #[option(
      key = "showHint",
      title = "Show hint on single click",
      about = "Reminds you with a short message when one click didn't join the channel",
      usual = false
   )]
   show_hint: bool,
}

impl Options {
   #[expect(
      clippy::cast_possible_truncation,
      clippy::cast_sign_loss,
      reason = "the number is between 1 and 5000"
   )]
   fn window(&self) -> u64 {
      self.window_ms.clamp(SHORTEST_MS, LONGEST_MS) as u64
   }
}

struct DoubleClickVoiceChannel;

#[velacord_sdk::plugin(
   platform: "desktop",
   options: Options,
   description: "Joins a voice channel only when you click it twice, so one wrong click does nothing",
   version: "0.1.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for DoubleClickVoiceChannel {
   async fn start() -> Result<(), String> {
      let hook = chat::watch_joins(JOIN).map_err(|err| {
         format!(
            "Voice channels still join with one click, this Discord version isn't supported: {}",
            err.name()
         )
      })?;
      HOOK.set(Some(hook));
      Ok(())
   }

   fn may_join(_tag: u32, channel: u64) -> bool {
      let options = Options::load();
      let at = app::clock();
      let second = FIRST.take().is_some_and(|first| {
         first.channel == channel && at.saturating_sub(first.at) <= options.window()
      });
      if second {
         return true;
      }
      FIRST.set(Some(FirstClick { channel, at }));
      if options.show_hint {
         screen::toast("Click the channel twice to join");
      }
      false
   }
}
