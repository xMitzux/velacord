mod notice;
mod opts;

use std::collections::HashMap;

use velacord_sdk::{
   Hold,
   app,
   events,
   events::{
      Heard,
      Only,
   },
   options,
   options::OptionRow,
   past,
};

const MESSAGES: u32 = 1;
const HOOK_SETTINGS: u32 = 2;
const ALL_MESSAGES: i64 = 0;
const INHERIT: i64 = 3;
const SETTINGS_EVERY_MS: u32 = 10 * 60_000;
const CHANNEL_LIMIT: usize = 500;

#[derive(Clone, Copy, Default)]
struct Options {
   window_ms: u64,
   dms:       bool,
   personal:  bool,
}

#[derive(Default)]
struct State {
   options:  Options,
   last:     HashMap<u64, u64>,
   servers:  HashMap<u64, i64>,
   channels: HashMap<u64, i64>,
}

velacord_sdk::memory! {
   STATE: State;
}

fn load_options() -> Options {
   Options {
      window_ms: opts::count("window", 5).max(1) * 60_000,
      dms:       opts::flag("dms", false),
      personal:  opts::flag("personal", true),
   }
}

async fn load_notification_levels() {
   let mut servers = HashMap::new();
   let mut channels = HashMap::new();
   for row in past::rows(
      "SELECT CAST(v AS TEXT) FROM user_guild_settings",
      Vec::new(),
   )
   .await
   {
      let Some(settings) = row.tree(0) else {
         continue;
      };
      let Some(guild) = settings.guild() else {
         continue;
      };
      let level = settings.whole("message_notifications").unwrap_or(INHERIT);
      servers.insert(guild, level);
      for item in settings.list("channel_overrides") {
         let level = item.whole("message_notifications").unwrap_or(INHERIT);
         if let Some(channel) = item.channel()
            && level != INHERIT
         {
            channels.insert(channel, level);
         }
      }
   }
   STATE.with_borrow_mut(|state| {
      state.servers = servers;
      state.channels = channels;
   });
}

fn every_message_notifies(state: &State, channel: u64, guild: Option<u64>) -> bool {
   let Some(guild) = guild else {
      return true;
   };
   if let Some(level) = state.channels.get(&channel) {
      return *level == ALL_MESSAGES;
   }
   state
      .servers
      .get(&guild)
      .is_some_and(|level| *level == ALL_MESSAGES)
}

fn hold_back(payload: &Heard) -> bool {
   let (Some(me), Some(channel), Some(author)) = (app::me(), payload.channel(), payload.author())
   else {
      return false;
   };
   if author == me || notice::already_silent(payload) {
      return false;
   }
   let json = payload;
   let ping = notice::classify(&json, me);
   let at = app::clock();
   let guild = json.guild();
   STATE.with_borrow_mut(|state| {
      let options = state.options;
      if !ping.notifies() && !every_message_notifies(state, channel, guild) {
         return false;
      }
      if ping == notice::Ping::Direct && !options.dms {
         return false;
      }
      if matches!(ping, notice::Ping::Mention | notice::Ping::Reply) && options.personal {
         return false;
      }
      match state.last.get(&channel) {
         Some(last) if at.saturating_sub(*last) < options.window_ms => true,
         _ => {
            if state.last.len() >= CHANNEL_LIMIT {
               let window = options.window_ms;
               state
                  .last
                  .retain(|_, last| at.saturating_sub(*last) < window);
            }
            state.last.insert(channel, at);
            false
         },
      }
   })
}

struct PingCooldown;

#[velacord_sdk::plugin(
   description: "After a chat notifies you, keeps its next messages quiet for a few minutes, so a busy group chat or channel pings you once instead of every message",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for PingCooldown {
   async fn start() -> Result<(), String> {
      options::show(&[
         OptionRow::one_of(
            [
               "window",
               "Quiet for",
               "How long a chat stays quiet after it notified you",
            ],
            "5",
            &[
               ["1", "1 minute"],
               ["2", "2 minutes"],
               ["5", "5 minutes"],
               ["10", "10 minutes"],
               ["30", "30 minutes"],
            ],
         ),
         OptionRow::switch(
            [
               "personal",
               "Mentions of me always notify",
               "Messages that mention or reply to me still notify, even during the quiet time",
            ],
            true,
         ),
         OptionRow::switch(
            [
               "dms",
               "Also direct messages",
               "Apply the quiet time to one-on-one direct messages too, not only group chats and servers",
            ],
            false,
         ),
      ]);
      let all = Only::ALL;
      events::listen_first(MESSAGES, "MESSAGE_CREATE", all).hold()?;
      STATE.with_borrow_mut(|state| {
         state.options = load_options();
      });
      load_notification_levels().await;
      app::later(HOOK_SETTINGS, 0);
      Ok(())
   }

   async fn later(tag: u32, _id: u64) {
      if tag == HOOK_SETTINGS {
         loop {
            app::sleep(SETTINGS_EVERY_MS).await;
            load_notification_levels().await;
         }
      }
   }

   fn passes(tag: u32, payload: &Heard) -> bool {
      if tag == MESSAGES && hold_back(payload) {
         notice::silence(payload);
      }
      true
   }

   async fn changed(_key: String, _value: options::Value) {
      STATE.with_borrow_mut(|state| {
         state.options = load_options();
         state.last.clear();
      });
   }
}
