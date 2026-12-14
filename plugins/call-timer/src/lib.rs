use std::cell::RefCell;

use velacord::plugin::{
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::{
      current_user,
      now,
      sleep,
   },
   ui::{
      Panel,
      UserPanel,
      add_user_panel,
      set_voice_card_note,
   },
};
use velacord_sdk::Event;

#[derive(Default)]
struct State {
   hooks:   Vec<Subscription>,
   panel:   Option<UserPanel>,
   me:      Option<u64>,
   session: Option<String>,
   channel: Option<u64>,
   started: u64,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn format(ms: u64) -> String {
   let seconds = ms / 1000;
   let minutes = seconds / 60;
   if minutes >= 60 {
      format!("{}:{:02}:{:02}", minutes / 60, minutes % 60, seconds % 60)
   } else {
      format!("{minutes}:{:02}", seconds % 60)
   }
}

fn show(state: &mut State, since: u64) {
   let elapsed = format(now().saturating_sub(since));
   if set_voice_card_note(Some(&elapsed)) {
      return;
   }
   if state.panel.is_none() {
      state.panel = add_user_panel(None).ok();
   }
   if let Some(panel) = &state.panel {
      panel.update(Some(&drawn(&elapsed)));
   }
}

fn hide(state: &State) {
   set_voice_card_note(None);
   if let Some(panel) = &state.panel {
      panel.update(None);
   }
}

fn drawn(elapsed: &str) -> Panel {
   Panel {
      image:    None,
      title:    format!("In call \u{b7} {elapsed}"),
      subtitle: String::new(),
      progress: None,
      buttons:  Vec::new(),
   }
}

fn follow(state: &mut State, channel: Option<u64>, session: Option<String>) -> Option<u64> {
   let channel = if session.is_some() && session != state.session {
      None
   } else {
      channel
   };
   if channel == state.channel {
      return None;
   }
   state.channel = channel;
   state.started = if channel.is_some() { now() } else { 0 };
   if state.started == 0 {
      hide(state);
      return None;
   }
   Some(state.started)
}

struct CallTimer;

#[velacord_sdk::plugin(
   platform: "desktop",
   grants: [gateway],
   description: "Shows how long you have been in a voice call, right in the voice panel",
   version: "0.4.0",
   author: "Velacord",
)]
impl Plugin for CallTimer {
   async fn init() -> Result<(), String> {
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let hooks = vec![
         subscribe(0, Event::Ready.name(), all)?,
         subscribe(0, Event::VoiceStateUpdate.name(), all)?,
      ];

      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.me = current_user();
      });
      Ok(())
   }

   async fn gateway_event(_tag: u32, payload: &Payload) {
      let json = payload.json();
      if payload.event() == Event::Ready.name() {
         let me = json
            .get("user")
            .and_then(|user| user.get("id"))
            .and_then(|id| id.unsigned());
         let session = json.get("session_id").and_then(|id| id.text());
         STATE.with_borrow_mut(|state| {
            state.me = me.or(state.me);
            state.session = session;
         });
         return;
      }

      let user = json.get("user_id").and_then(|id| id.unsigned());
      let channel = json.get("channel_id").and_then(|id| id.unsigned());
      let session = json.get("session_id").and_then(|id| id.text());
      let Some(since) = STATE.with_borrow_mut(|state| {
         if user.is_none() || user != state.me {
            return None;
         }
         follow(state, channel, session)
      }) else {
         return;
      };

      while STATE.with_borrow_mut(|state| {
         let live = state.started == since;
         if live {
            show(state, since);
         }
         live
      }) {
         let wait = 1000 - now().saturating_sub(since) % 1000;
         sleep(u32::try_from(wait).unwrap_or(1000)).await;
      }
   }
}
