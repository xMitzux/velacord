use std::{
   cell::RefCell,
   collections::BTreeMap,
};

use velacord_sdk::{
   Tree,
   app,
   data::{
      self,
      mark,
   },
   events::{
      self,
      Event,
      Heard,
      Listener,
      Only,
   },
   screen::{
      self,
      Note,
   },
};

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Messages,
   Voice,
}

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "servers",
      title = "Server pings too",
      about = "Keep mentions and other server notifications quiet as well, not only DMs",
      usual = true
   )]
   servers: bool,
   #[option(
      key = "summary",
      title = "Tell me what I missed",
      about = "After your stream, send one notification with who wrote to you",
      usual = true
   )]
   summary: bool,
}

#[derive(Default)]
struct State {
   streaming: bool,
   dms:       BTreeMap<String, u64>,
   mentions:  u64,
   hooks:     Vec<Listener>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn mentions_me(json: &Tree, me: u64) -> bool {
   json
      .at("mentions")
      .map(|list| {
         list
            .items()
            .iter()
            .any(|person| person.id("id") == Some(me))
      })
      .unwrap_or(false)
      || json.truth("mention_everyone") == Some(true)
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
         parts.push(if mentions == 1 {
            "1 mention".to_owned()
         } else {
            format!("{mentions} mentions")
         });
      }
      Some(format!("While you streamed: {}", parts.join(" and ")))
   })
}

fn voice_changed(json: &Tree) {
   let Some(me) = app::me() else {
      return;
   };
   if json.id("user_id") != Some(me) {
      return;
   }
   let streaming = json.id("channel_id").is_some() && json.truth("self_stream") == Some(true);
   let changed = STATE.with_borrow_mut(|state| {
      let changed = state.streaming != streaming;
      state.streaming = streaming;
      changed
   });
   if !changed {
      return;
   }
   if streaming {
      screen::toast("Notifications stay quiet while you stream");
      return;
   }
   let missed = summary();
   if Options::load().summary
      && let Some(text) = missed
   {
      screen::notify(&Note::new("Stream over", &text));
   }
}

struct StreamQuiet;

#[velacord_sdk::plugin(
   tags: Hook,
   options: Options,
   description: "Keeps message notifications from popping up while you go live on Discord, so viewers are less likely to see your DMs, and sums up what you missed afterwards. Other screen sharing is not detected",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for StreamQuiet {
   async fn start() -> Result<(), String> {
      let all = Only::ALL;
      let mut hooks = vec![events::listen_first(
         Hook::Messages,
         Event::MessageCreate,
         all,
      )?];
      match events::listen(Hook::Voice, Event::VoiceStateUpdate, all) {
         Ok(held) => hooks.push(held),
         Err(err) => app::note(&format!("stream-quiet: no voice events: {}", err.name())),
      }
      STATE.with_borrow_mut(|state| state.hooks = hooks);
      Ok(())
   }

   fn passes(_tag: Hook, payload: &Heard) -> bool {
      if !STATE.with_borrow(|state| state.streaming) {
         return true;
      }
      let Some(me) = app::me() else {
         return true;
      };
      let json = payload;
      let author = json.at("author");
      if author
         .as_ref()
         .and_then(|author| author.at("id"))
         .and_then(|id| id.as_id())
         == Some(me)
      {
         return true;
      }
      let private = json
         .at("guild_id")
         .is_none_or(|guild| guild.sort() == data::Kind::Nothing);
      if !private && !Options::load().servers {
         return true;
      }
      let Some(message) = payload.message() else {
         return true;
      };
      if message.marked(mark::SILENT) {
         return true;
      }
      if message.set_marks(message.marks() | mark::SILENT).is_err() {
         return true;
      }
      let name = author
         .as_ref()
         .and_then(|author| {
            ["global_name", "username"]
               .into_iter()
               .find_map(|key| author.field(key)?.as_text())
         })
         .unwrap_or_else(|| "someone".to_owned());
      STATE.with_borrow_mut(|state| {
         if private {
            *state.dms.entry(name).or_default() += 1;
         } else if mentions_me(&json, me) {
            state.mentions += 1;
         }
      });
      true
   }

   async fn heard(tag: Hook, payload: &Heard) {
      if tag == Hook::Voice {
         voice_changed(payload);
      }
   }
}
