mod cache;

use std::{
   cell::RefCell,
   collections::HashSet,
};

use exports::velacord::plugin::discord_write_handler::RequestVerdict;
use velacord::plugin::{
   discord::{
      Interceptor,
      Method,
      Request,
      Route,
   },
   discord_write::intercept_requests,
   entities::Body,
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::now,
   log::{
      Level,
      write,
   },
   ui::toast,
};
use velacord_sdk::{
   Api,
   Event,
};

const CONFIRM_MS: u64 = 30_000;
const PRIVATE_PREFIX: &str = "00000000000000000000:%";

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Send,
   Channels,
}

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "between_private",
      title = "Also between private chats",
      description = "Ask too when you forward from one DM or group chat into another one",
      default = false
   )]
   between_private: bool,
}

#[derive(Default)]
struct State {
   private:   HashSet<u64>,
   confirmed: Vec<(u64, u64, u64)>,
   held:      Vec<Interceptor>,
   hooks:     Vec<Subscription>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

async fn load_private() {
   let rows = cache::rows("SELECT k FROM channels WHERE k LIKE ?", vec![PRIVATE_PREFIX.to_owned()]).await;
   let found = rows
      .iter()
      .filter_map(|row| cache::cell_text(row.first()))
      .filter_map(|key| key.rsplit(':').next()?.parse::<u64>().ok())
      .collect::<HashSet<_>>();
   STATE.with_borrow_mut(|state| state.private.extend(found));
}

fn forwarded_from(body: &Body) -> Option<(u64, u64)> {
   let json = body.json()?;
   let reference = json.get("message_reference")?;
   if reference.get("type").and_then(|kind| kind.integer()) != Some(1) {
      return None;
   }
   let channel = reference.get("channel_id")?.unsigned()?;
   let message = reference.get("message_id").and_then(|id| id.unsigned()).unwrap_or(channel);
   Some((channel, message))
}

struct ForwardGuard;

#[velacord_sdk::plugin(
   tags: Hook,
   grants: [gateway, discord_write],
   settings: Options,
   description: "Asks once more before you forward a message from a DM or group chat into a server, so private talk doesn't end up in public by accident",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for ForwardGuard {
   async fn init() -> Result<(), String> {
      let held = intercept_requests(Hook::Send.into(), &Route {
         method:   Some(Method::Post),
         endpoint: Api::Messages.into(),
      });
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = Vec::new();
      match subscribe(Hook::Channels.into(), Event::ChannelCreate.name(), all) {
         Ok(hook) => hooks.push(hook),
         Err(err) => write(Level::Info, &format!("forward-guard: no channel events: {}", err.name())),
      }
      STATE.with_borrow_mut(|state| {
         state.held = vec![held];
         state.hooks = hooks;
      });
      load_private().await;
      Ok(())
   }

   async fn gateway_event(_tag: Hook, payload: &Payload) {
      let json = payload.json();
      let private = json.get("guild_id").and_then(|guild| guild.unsigned()).is_none()
         && matches!(json.get("type").and_then(|kind| kind.integer()), Some(1 | 3));
      if private && let Some(id) = json.get("id").and_then(|id| id.unsigned()) {
         STATE.with_borrow_mut(|state| state.private.insert(id));
      }
   }

   fn discord_request(_tag: Hook, request: Request, body: &Body) -> RequestVerdict {
      let Some((source, message)) = forwarded_from(body) else {
         return RequestVerdict::Keep;
      };
      let Some(target) = request.channel else {
         return RequestVerdict::Keep;
      };
      let between_private = Options::load().between_private;
      let hold = STATE.with_borrow_mut(|state| {
         if !state.private.contains(&source) {
            return false;
         }
         if state.private.contains(&target) && !between_private {
            return false;
         }
         let at = now();
         state.confirmed.retain(|(_, _, held_at)| at.saturating_sub(*held_at) < CONFIRM_MS);
         let before = state.confirmed.len();
         state
            .confirmed
            .retain(|(held_message, held_target, _)| !(*held_message == message && *held_target == target));
         if state.confirmed.len() != before {
            return false;
         }
         state.confirmed.push((message, target, at));
         true
      });
      if !hold {
         return RequestVerdict::Keep;
      }
      toast("Not forwarded: this message comes from a private chat. Forward it again within 30 seconds to post it anyway");
      RequestVerdict::Drop
   }
}
