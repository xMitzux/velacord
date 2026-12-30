mod notice;
mod opts;

use std::collections::{
   HashSet,
   VecDeque,
};

use velacord_sdk::{
   Hold,
   app,
   events,
   events::{
      Heard,
      Only,
   },
   names,
   options,
   options::{
      IdKind,
      OptionRow,
   },
   screen,
   screen::Note,
   wording,
};

const MESSAGES: u32 = 1;
const SEEN_LIMIT: usize = 200;
const PREVIEW: usize = 140;

#[derive(Clone, Default)]
struct Options {
   bots:    bool,
   open:    bool,
   ignored: HashSet<u64>,
}

#[derive(Default)]
struct State {
   options: Options,
   seen:    VecDeque<u64>,
}

velacord_sdk::memory! {
   STATE: State;
}

fn load_options() -> Options {
   Options {
      bots:    opts::flag("bots", false),
      open:    opts::flag("open", false),
      ignored: wording::ids(&opts::words("ignoredServers", "")),
   }
}

async fn on_message(payload: &Heard) {
   let (Some(me), Some(author), Some(channel), Some(id)) = (
      app::me(),
      payload.author(),
      payload.channel(),
      payload.id("id"),
   ) else {
      return;
   };
   if author == me {
      return;
   }
   let json = payload;
   if !notice::replies_to_me(&json, me) || notice::mentions_me(&json, me) {
      return;
   }
   let guild = json.guild();
   let Some(guild) = guild else {
      return;
   };
   let options = STATE.with_borrow(|state| state.options.clone());
   if options.ignored.contains(&guild) || (notice::from_bot(&json) && !options.bots) {
      return;
   }
   if !options.open && screen::here().channel == Some(channel) {
      return;
   }
   let fresh = STATE.with_borrow_mut(|state| {
      if state.seen.contains(&id) {
         return false;
      }
      state.seen.push_back(id);
      if state.seen.len() > SEEN_LIMIT {
         state.seen.pop_front();
      }
      true
   });
   if !fresh {
      return;
   }
   let name = names::speaker(&json);
   let place = names::place(channel, Some(guild)).await;
   screen::notify(&Note::new(
      &format!("{name} replied to you without a ping"),
      &format!("In {place}: {}", notice::preview(&json, PREVIEW)),
   ));
}

struct SilentReplyAlert;

#[velacord_sdk::plugin(
   description: "Tells you when someone replies to your message in a server but turned the ping off, so quiet replies don't slip by",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for SilentReplyAlert {
   async fn start() -> Result<(), String> {
      options::show(&[
         OptionRow::switch(
            [
               "bots",
               "Also replies from bots",
               "Tell me when a bot replies to me without a ping",
            ],
            false,
         ),
         OptionRow::switch(
            [
               "open",
               "Also in the chat I have open",
               "Tell me even when I am looking at that channel already",
            ],
            false,
         ),
         OptionRow::line(
            [
               "ignoredServers",
               "Ignored servers",
               "No alerts for replies in these servers",
            ],
            "",
         ),
      ]);
      opts::id_lists(&[("ignoredServers", IdKind::Servers)]);
      let all = Only::ALL;
      events::listen(MESSAGES, "MESSAGE_CREATE", all)
         .needed("This Discord version doesn't share new messages with plugins")?;
      STATE.with_borrow_mut(|state| {
         state.options = load_options();
      });
      Ok(())
   }

   async fn heard(_tag: u32, payload: &Heard) {
      on_message(payload).await;
   }

   async fn changed(_key: String, _value: options::Value) {
      STATE.with_borrow_mut(|state| state.options = load_options());
   }
}
