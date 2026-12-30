mod links;
mod trackers;

use velacord_sdk::{
   Hold,
   Spot,
   Verdict,
   app,
   events,
   events::{
      Event,
      Heard,
      Only,
   },
   typing,
   typing::Moment,
};

const OUTGOING: u32 = 1;
const INCOMING: u32 = 2;

struct ClearUrls;

#[velacord_sdk::plugin(
   description: "Cuts the part for tracking off links, in the messages you send and in the ones you get",
   version: "0.4.3",
   author: "Velacord",
)]
impl Plugin for ClearUrls {
   async fn start() -> Result<(), String> {
      let everywhere = Only::ALL;
      events::listen_first(INCOMING, Event::MessageCreate, everywhere).hold()?;
      events::listen_first(INCOMING, Event::MessageUpdate, everywhere).hold()?;
      typing::follow(OUTGOING, Moment::Send).hold()?;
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
