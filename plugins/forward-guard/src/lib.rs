mod cache;

use std::{
   cell::RefCell,
   collections::HashSet,
};

use velacord_sdk::{
   Tree,
   Verdict,
   app,
   events::{
      self,
      Event,
      Heard,
      Listener,
      Only,
   },
   rest::{
      self,
      Endpoint,
      Method,
      Request,
      Route,
   },
   screen,
};

const CONFIRM_MS: u64 = 30_000;
const PRIVATE_PREFIX: &str = "00000000000000000000:%";

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Send,
   Channels,
}

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "between_private",
      title = "Also between private chats",
      about = "Ask too when you forward from one DM or group chat into another one",
      usual = false
   )]
   between_private: bool,
}

#[derive(Default)]
struct State {
   private:   HashSet<u64>,
   confirmed: Vec<(u64, u64, u64)>,
   held:      Vec<rest::Watch>,
   hooks:     Vec<Listener>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

async fn load_private() {
   let rows = cache::rows("SELECT k FROM channels WHERE k LIKE ?", vec![
      PRIVATE_PREFIX.to_owned(),
   ])
   .await;
   let found = rows
      .iter()
      .filter_map(|row| cache::cell_text(row.first()))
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
   let channel = reference.id("channel_id")?;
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
      let held = rest::hold_requests(
         Hook::Send,
         &Route::to(Endpoint::Messages).only(Method::Post),
      );
      let all = Only::ALL;
      let mut hooks = Vec::new();
      match events::listen(Hook::Channels, Event::ChannelCreate, all) {
         Ok(hook) => hooks.push(hook),
         Err(err) => app::note(&format!("forward-guard: no channel events: {}", err.name())),
      }
      STATE.with_borrow_mut(|state| {
         state.held = vec![held];
         state.hooks = hooks;
      });
      load_private().await;
      Ok(())
   }

   async fn heard(_tag: Hook, payload: &Heard) {
      let json = payload;
      let private = json.id("guild_id").is_none() && matches!(json.whole("type"), Some(1 | 3));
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
