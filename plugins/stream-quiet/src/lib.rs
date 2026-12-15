use std::{
   cell::RefCell,
   collections::BTreeMap,
};

use exports::velacord::plugin::rewrite_handler::Verdict;
use velacord::plugin::{
   entities::MessageFlags,
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::current_user,
   json::{
      Kind as JsonKind,
      Value,
   },
   log::{
      Level,
      write,
   },
   rewrite::intercept,
   ui::{
      notify,
      toast,
   },
};
use velacord_sdk::Event;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Messages,
   Voice,
}

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "servers",
      title = "Server pings too",
      description = "Keep mentions and other server notifications quiet as well, not only DMs",
      default = true
   )]
   servers: bool,
   #[setting(
      key = "summary",
      title = "Tell me what I missed",
      description = "After your stream, send one notification with who wrote to you",
      default = true
   )]
   summary: bool,
}

#[derive(Default)]
struct State {
   streaming: bool,
   dms:       BTreeMap<String, u64>,
   mentions:  u64,
   hooks:     Vec<Subscription>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn mentions_me(json: &Value, me: u64) -> bool {
   json.get("mentions")
      .map(|list| list.items().iter().any(|person| person.get("id").and_then(|id| id.unsigned()) == Some(me)))
      .unwrap_or(false)
      || json.get("mention_everyone").and_then(|flag| flag.boolean()) == Some(true)
}

fn summary() -> Option<String> {
   STATE.with_borrow_mut(|state| {
      let dms = std::mem::take(&mut state.dms);
      let mentions = std::mem::take(&mut state.mentions);
      if dms.is_empty() && mentions == 0 {
         return None;
      }
      let mut parts = Vec::new();
      if !dms.is_empty() {
         let total: u64 = dms.values().sum();
         let names = dms.keys().take(4).cloned().collect::<Vec<_>>().join(", ");
         let noun = if total == 1 { "DM" } else { "DMs" };
         parts.push(format!("{total} {noun} from {names}"));
      }
      if mentions > 0 {
         parts.push(if mentions == 1 { "1 mention".to_owned() } else { format!("{mentions} mentions") });
      }
      Some(format!("While you streamed: {}", parts.join(" and ")))
   })
}

fn voice_changed(json: &Value) {
   let Some(me) = current_user() else {
      return;
   };
   if json.get("user_id").and_then(|id| id.unsigned()) != Some(me) {
      return;
   }
   let streaming = json.get("channel_id").and_then(|id| id.unsigned()).is_some()
      && json.get("self_stream").and_then(|flag| flag.boolean()) == Some(true);
   let changed = STATE.with_borrow_mut(|state| {
      let changed = state.streaming != streaming;
      state.streaming = streaming;
      changed
   });
   if !changed {
      return;
   }
   if streaming {
      toast("Notifications stay quiet while you stream");
      return;
   }
   let missed = summary();
   if Options::load().summary
      && let Some(text) = missed
   {
      notify("Stream over", Some(&text), false);
   }
}

struct StreamQuiet;

#[velacord_sdk::plugin(
   tags: Hook,
   grants: [rewrite],
   settings: Options,
   description: "Keeps message notifications from popping up while you go live on Discord, so viewers are less likely to see your DMs, and sums up what you missed afterwards. Other screen sharing is not detected",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for StreamQuiet {
   async fn init() -> Result<(), String> {
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = vec![intercept(Hook::Messages.into(), Event::MessageCreate.name(), all)?];
      match subscribe(Hook::Voice.into(), Event::VoiceStateUpdate.name(), all) {
         Ok(held) => hooks.push(held),
         Err(err) => write(Level::Info, &format!("stream-quiet: no voice events: {}", err.name())),
      }
      STATE.with_borrow_mut(|state| state.hooks = hooks);
      Ok(())
   }

   fn rewrite(_tag: Hook, payload: &Payload) -> Verdict {
      if !STATE.with_borrow(|state| state.streaming) {
         return Verdict::Keep;
      }
      let Some(me) = current_user() else {
         return Verdict::Keep;
      };
      let json = payload.json();
      let author = json.get("author");
      if author.as_ref().and_then(|author| author.get("id")).and_then(|id| id.unsigned()) == Some(me) {
         return Verdict::Keep;
      }
      let private = json.get("guild_id").is_none_or(|guild| guild.kind() == JsonKind::Null);
      if !private && !Options::load().servers {
         return Verdict::Keep;
      }
      let Some(message) = payload.message() else {
         return Verdict::Keep;
      };
      if message.flags().contains(MessageFlags::SUPPRESS_NOTIFICATIONS) {
         return Verdict::Keep;
      }
      if message.set_flags(message.flags() | MessageFlags::SUPPRESS_NOTIFICATIONS).is_err() {
         return Verdict::Keep;
      }
      let name = author
         .as_ref()
         .and_then(|author| ["global_name", "username"].into_iter().find_map(|key| author.get(key)?.text()))
         .unwrap_or_else(|| "someone".to_owned());
      STATE.with_borrow_mut(|state| {
         if private {
            *state.dms.entry(name).or_default() += 1;
         } else if mentions_me(&json, me) {
            state.mentions += 1;
         }
      });
      Verdict::Keep
   }

   async fn gateway_event(tag: Hook, payload: &Payload) {
      if tag == Hook::Voice {
         voice_changed(&payload.json());
      }
   }
}
