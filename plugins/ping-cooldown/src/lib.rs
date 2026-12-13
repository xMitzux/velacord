mod cache;
mod notice;
mod opts;

use std::{
   cell::RefCell,
   collections::HashMap,
};

use exports::velacord::plugin::rewrite_handler::Verdict;
use velacord::plugin::{
   json::Value,
   gateway::{
      Filter,
      Payload,
      Subscription,
   },
   host::{
      current_user,
      defer,
      now,
      sleep,
   },
   rewrite::intercept,
   settings::{
      Value as SettingValue,
      define,
   },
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
   hooks:    Vec<Subscription>,
   options:  Options,
   last:     HashMap<u64, u64>,
   servers:  HashMap<u64, i64>,
   channels: HashMap<u64, i64>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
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
   for row in cache::rows("SELECT CAST(v AS TEXT) FROM user_guild_settings", Vec::new()).await {
      let Some(settings) = cache::cell_text(row.first()).and_then(|text| Value::parse(&text)) else {
         continue;
      };
      let Some(guild) = cache::id(&settings, "guild_id") else {
         continue;
      };
      let level = settings.get("message_notifications").and_then(|level| level.integer()).unwrap_or(INHERIT);
      servers.insert(guild, level);
      for item in settings.get("channel_overrides").map(|list| list.items()).unwrap_or_default() {
         let level = item.get("message_notifications").and_then(|level| level.integer()).unwrap_or(INHERIT);
         if let Some(channel) = cache::id(&item, "channel_id")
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
   state.servers.get(&guild).is_some_and(|level| *level == ALL_MESSAGES)
}

fn hold_back(payload: &Payload) -> bool {
   let (Some(me), Some(channel), Some(author)) = (current_user(), payload.channel(), payload.author()) else {
      return false;
   };
   if author == me || notice::already_silent(payload) {
      return false;
   }
   let json = payload.json();
   let ping = notice::classify(&json, me);
   let at = now();
   let guild = notice::guild_of(&json);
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
               state.last.retain(|_, last| at.saturating_sub(*last) < window);
            }
            state.last.insert(channel, at);
            false
         },
      }
   })
}

struct PingCooldown;

#[velacord_sdk::plugin(
   grants: [rewrite],
   description: "After a chat notifies you, keeps its next messages quiet for a few minutes, so a busy group chat or channel pings you once instead of every message",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for PingCooldown {
   async fn init() -> Result<(), String> {
      define(&[
         opts::picker(
            "window",
            "Quiet for",
            "How long a chat stays quiet after it notified you",
            &[("1", "1 minute"), ("2", "2 minutes"), ("5", "5 minutes"), ("10", "10 minutes"), ("30", "30 minutes")],
            "5",
         ),
         opts::switch(
            "personal",
            "Mentions of me always notify",
            "Messages that mention or reply to me still notify, even during the quiet time",
            true,
         ),
         opts::switch(
            "dms",
            "Also direct messages",
            "Apply the quiet time to one-on-one direct messages too, not only group chats and servers",
            false,
         ),
      ]);
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let hook = intercept(MESSAGES, "MESSAGE_CREATE", all)?;
      STATE.with_borrow_mut(|state| {
         state.hooks = vec![hook];
         state.options = load_options();
      });
      load_notification_levels().await;
      defer(HOOK_SETTINGS, 0);
      Ok(())
   }

   async fn deferred(tag: u32, _id: u64) {
      if tag == HOOK_SETTINGS {
         loop {
            sleep(SETTINGS_EVERY_MS).await;
            load_notification_levels().await;
         }
      }
   }

   fn rewrite(tag: u32, payload: &Payload) -> Verdict {
      if tag == MESSAGES && hold_back(payload) {
         notice::silence(payload);
      }
      Verdict::Keep
   }

   async fn setting_changed(_key: String, _value: SettingValue) {
      STATE.with_borrow_mut(|state| {
         state.options = load_options();
         state.last.clear();
      });
   }
}
