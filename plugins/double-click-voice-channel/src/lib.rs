use std::cell::{
   Cell,
   RefCell,
};

use exports::velacord::plugin::voice_join_handler::Verdict;
use velacord::plugin::{
   host::now,
   ui::{
      Mounted,
      hook_voice_join_requests,
      toast,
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
   static HOOK: RefCell<Option<Mounted>> = const { RefCell::new(None) };
   static FIRST: Cell<Option<FirstClick>> = const { Cell::new(None) };
}

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "windowMs",
      title = "Double-click window (ms)",
      description = "How far apart your two clicks may be, in milliseconds. 1000 is one second, 5000 is the most",
      default = 500.0
   )]
   window_ms: f64,
   #[setting(
      key = "showHint",
      title = "Show hint on single click",
      description = "Reminds you with a short message when one click didn't join the channel",
      default = false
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
   settings: Options,
   grants: [],
   description: "Joins a voice channel only when you click it twice, so one wrong click does nothing",
   version: "0.1.1",
   author: "Velacord",
   enabled: false,
   min_velacord: "2026.12.11.1614",
)]
impl Plugin for DoubleClickVoiceChannel {
   async fn init() -> Result<(), String> {
      let hook = hook_voice_join_requests(JOIN).map_err(|err| {
         format!(
            "Voice channels still join with one click, this Discord version isn't supported: {}",
            err.name()
         )
      })?;
      HOOK.set(Some(hook));
      Ok(())
   }

   fn voice_join_requested(_tag: u32, channel: u64) -> Verdict {
      let options = Options::load();
      let at = now();
      let second = FIRST.take().is_some_and(|first| {
         first.channel == channel && at.saturating_sub(first.at) <= options.window()
      });
      if second {
         return Verdict::Keep;
      }
      FIRST.set(Some(FirstClick { channel, at }));
      if options.show_hint {
         toast("Click the channel twice to join");
      }
      Verdict::Drop
   }
}
