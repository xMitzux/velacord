use std::collections::HashSet;

use velacord_sdk::{
   Hold,
   Tree,
   Verdict,
   app,
   events,
   events::{
      Event,
      Heard,
      Only,
   },
   past,
   rest,
   rest::{
      Endpoint,
      Method,
      Request,
      Route,
   },
   screen,
   stay,
};

const CONFIRM_MS: u64 = 30_000;
const PRIVATE_PREFIX: &str = "00000000000000000000:%";

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Send,
   Channels,
}

velacord_sdk::options! {
   between_private as "between_private" = switch(off),
      "Also between private chats",
      "Ask too when you forward from one DM or group chat into another one";
}

#[derive(Default)]
struct State {
   private:   HashSet<u64>,
   confirmed: Vec<(u64, u64, u64)>,
}

velacord_sdk::memory! {
   STATE: State;
}

async fn load_private() {
   let rows = past::rows("SELECT k FROM channels WHERE k LIKE ?", vec![
      PRIVATE_PREFIX.to_owned(),
   ])
   .await;
   let found = rows
      .iter()
      .filter_map(|row| row.text(0))
      .filter_map(|key| key.rsplit(':').next()?.parse::<u64>().ok())
      .collect::<HashSet<_>>();
   STATE.with_borrow_mut(|state| state.private.extend(found));
}

fn forwarded_from(body: &Tree) -> Option<(u64, u64)> {
   let json = body.at("")?;
   let reference = json.at("message_reference")?;
   if reference.whole("type") != Some(1) {
      return None;
   }
   let channel = reference.channel()?;
   let message = reference.id("message_id").unwrap_or(channel);
   Some((channel, message))
}

struct ForwardGuard;

#[velacord_sdk::plugin(
   tags: Hook,
   options: Options,
   description: "Asks once more before you forward a message from a DM or group chat into a server, so private talk doesn't end up in public by accident",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for ForwardGuard {
   async fn start() -> Result<(), String> {
      stay(rest::hold_requests(
         Hook::Send,
         &Route::to(Endpoint::Messages).only(Method::Post),
      ));
      let all = Only::ALL;
      events::listen(Hook::Channels, Event::ChannelCreate, all).offer("no channel events");
      load_private().await;
      Ok(())
   }

   async fn heard(_tag: Hook, payload: &Heard) {
      let json = payload;
      let private = json.guild().is_none() && matches!(json.whole("type"), Some(1 | 3));
      if private && let Some(id) = json.id("id") {
         STATE.with_borrow_mut(|state| state.private.insert(id));
      }
   }

   fn asked(_tag: Hook, request: Request, body: &Tree) -> Verdict {
      let Some((source, message)) = forwarded_from(body) else {
         return Verdict::Keep;
      };
      let Some(target) = request.channel else {
         return Verdict::Keep;
      };
      let between_private = Options::load().between_private;
      let hold = STATE.with_borrow_mut(|state| {
         if !state.private.contains(&source) {
            return false;
         }
         if state.private.contains(&target) && !between_private {
            return false;
         }
         let at = app::clock();
         state
            .confirmed
            .retain(|(_, _, held_at)| at.saturating_sub(*held_at) < CONFIRM_MS);
         let before = state.confirmed.len();
         state.confirmed.retain(|(held_message, held_target, _)| {
            !(*held_message == message && *held_target == target)
         });
         if state.confirmed.len() != before {
            return false;
         }
         state.confirmed.push((message, target, at));
         true
      });
      if !hold {
         return Verdict::Keep;
      }
      screen::toast(
         "Not forwarded: this message comes from a private chat. Forward it again within 30 seconds to post it anyway",
      );
      Verdict::Drop
   }
}
