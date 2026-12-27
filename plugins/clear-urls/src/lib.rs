mod links;
mod trackers;

use std::cell::RefCell;

use exports::velacord::plugin::{
   messages_handler::Verdict as SendVerdict,
   rewrite_handler::Verdict,
};
use velacord::plugin::{
   gateway::{
      Filter,
      Payload,
      Subscription,
   },
   log::{
      Level,
      write,
   },
   messages::{
      SendHook,
      hook_send,
   },
   rewrite::{
      intercept,
      set_content,
   },
   types::Place,
};
use velacord_sdk::Event;

const OUTGOING: u32 = 1;
const INCOMING: u32 = 2;

#[derive(Default)]
struct State {
   outgoing: Option<SendHook>,
   incoming: Vec<Subscription>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

struct ClearUrls;

#[velacord_sdk::plugin(
   grants: [rewrite, messages],
   description: "Cuts the part for tracking off links, in the messages you send and in the ones you get",
   version: "0.4.2",
   author: "Velacord",
)]
impl Plugin for ClearUrls {
   async fn init() -> Result<(), String> {
      let everywhere = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let incoming = vec![
         intercept(INCOMING, Event::MessageCreate.name(), everywhere)?,
         intercept(INCOMING, Event::MessageUpdate.name(), everywhere)?,
      ];
      STATE.with_borrow_mut(|state| {
         state.outgoing = Some(hook_send(OUTGOING));
         state.incoming = incoming;
      });
      Ok(())
   }

   fn send(_tag: u32, text: String, _place: Place) -> SendVerdict {
      links::cleaned(&text).map_or(SendVerdict::Keep, SendVerdict::Replace)
   }

   fn rewrite(_tag: u32, payload: &Payload) -> Verdict {
      let short = payload.content().and_then(|text| links::cleaned(&text));
      if let Some(short) = short
         && let Err(err) = set_content(payload, &short)
      {
         write(Level::Info, &format!("clear-urls: a message kept its long link: {}", err.name()));
      }
      Verdict::Keep
   }
}
