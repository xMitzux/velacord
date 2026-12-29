mod links;
mod trackers;

use std::cell::RefCell;

use velacord_sdk::{
   Spot,
   Verdict,
   app,
   events::{
      self,
      Event,
      Heard,
      Listener,
      Only,
   },
   typing::{
      self,
      Moment,
   },
};

const OUTGOING: u32 = 1;
const INCOMING: u32 = 2;

#[derive(Default)]
struct State {
   outgoing: Option<typing::Watch>,
   incoming: Vec<Listener>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

struct ClearUrls;

#[velacord_sdk::plugin(
   description: "Cuts the part for tracking off links, in the messages you send and in the ones you get",
   version: "0.4.3",
   author: "Velacord",
)]
impl Plugin for ClearUrls {
   async fn start() -> Result<(), String> {
      let everywhere = Only::ALL;
      let incoming = vec![
         events::listen_first(INCOMING, Event::MessageCreate, everywhere)?,
         events::listen_first(INCOMING, Event::MessageUpdate, everywhere)?,
      ];
      let hook = typing::follow(OUTGOING, Moment::Send)?;
      STATE.with_borrow_mut(|state| {
         state.outgoing = Some(hook);
         state.incoming = incoming;
      });
      Ok(())
   }

   fn before_send(_tag: u32, text: String, _place: Spot) -> Verdict {
      links::cleaned(&text).map_or(Verdict::Keep, Verdict::Swap)
   }

   fn passes(_tag: u32, payload: &Heard) -> bool {
      let short = payload.content().and_then(|text| links::cleaned(&text));
      if let Some(short) = short
         && let Err(err) = payload.put_text("content", &short)
      {
         app::note(&format!(
            "clear-urls: a message kept its long link: {}",
            err.name()
         ));
      }
      true
   }
}
