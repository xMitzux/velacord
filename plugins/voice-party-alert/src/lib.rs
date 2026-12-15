mod cache;
mod opts;
mod voice;

use std::{
   cell::RefCell,
   collections::{
      HashMap,
      HashSet,
   },
};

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
   },
   log::{
      Level,
      write,
   },
   settings::{
      IdKind,
      Value as SettingValue,
      define,
   },
   ui::notify,
};

const HOOK_VOICE: u32 = 1;
const COOLDOWN_MS: u64 = 2 * 3_600_000;
const NAMES_SHOWN: usize = 5;

#[derive(Clone, Default)]
struct Options {
   servers:      HashSet<u64>,
   threshold:    usize,
   friends_only: bool,
}

#[derive(Default)]
struct State {
   hooks:    Vec<Subscription>,
   options:  Option<Options>,
   friends:  HashSet<u64>,
   alerted:  HashMap<u64, u64>,
   learned:  HashSet<u64>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn load_options() -> Options {
   Options {
      servers:      cache::id_list(&opts::words("servers", "")),
      threshold:    opts::count("threshold", 5).max(2) as usize,
      friends_only: opts::flag("friendsOnly", false),
   }
}

fn options() -> Options {
   STATE.with_borrow_mut(|state| state.options.get_or_insert_with(load_options).clone())
}

async fn check(channel: u64, guild: u64, seeding: bool) {
   let options = options();
   if !options.servers.contains(&guild) {
      return;
   }
   let me = current_user();
   let inside = voice::in_channel(channel);
   let count = inside.len();
   let at = now();
   let fire = STATE.with_borrow_mut(|state| {
      let first_look = state.learned.insert(channel);
      if count * 2 < options.threshold {
         state.alerted.remove(&channel);
         return false;
      }
      if count < options.threshold {
         return false;
      }
      if seeding || first_look {
         state.alerted.insert(channel, at);
         return false;
      }
      if state.alerted.get(&channel).is_some_and(|last| at.saturating_sub(*last) < COOLDOWN_MS) {
         return false;
      }
      if inside.iter().any(|(user, _)| Some(*user) == me) {
         return false;
      }
      if options.friends_only && !inside.iter().any(|(user, _)| state.friends.contains(user)) {
         return false;
      }
      state.alerted.insert(channel, at);
      true
   });
   if !fire {
      return;
   }
   let friends = STATE.with_borrow(|state| state.friends.clone());
   let mut ordered = inside.clone();
   ordered.sort_by_key(|(user, voice)| (!friends.contains(user), voice.since));
   let mut names = Vec::new();
   for (user, _) in ordered.iter().take(NAMES_SHOWN) {
      names.push(cache::user_name(*user).await);
   }
   let more = count.saturating_sub(NAMES_SHOWN);
   let mut who = names.join(", ");
   if more > 0 {
      who.push_str(&format!(" and {more} more"));
   }
   let place = cache::place_label(channel, Some(guild)).await;
   notify(&format!("{count} people are hanging out in voice"), Some(&format!("{place}: {who}")), false);
}

struct VoicePartyAlert;

#[velacord_sdk::plugin(
   grants: [gateway],
   description: "Tells you when a voice channel in a server you pick fills up, so you can join while the group is together",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for VoicePartyAlert {
   async fn init() -> Result<(), String> {
      define(&[
         opts::text("servers", "Servers", "The servers to watch", ""),
         opts::picker(
            "threshold",
            "Tell me at",
            "How many people need to be in one voice channel",
            &[("3", "3 people"), ("4", "4 people"), ("5", "5 people"), ("8", "8 people"), ("12", "12 people")],
            "5",
         ),
         opts::switch(
            "friendsOnly",
            "Only with a friend inside",
            "Only tell me when at least one of my friends is in that channel",
            false,
         ),
      ]);
      opts::id_lists(&[("servers", IdKind::Servers)]);
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = Vec::new();
      for event in voice::EVENTS {
         match subscribe(HOOK_VOICE, event, all) {
            Ok(hook) => hooks.push(hook),
            Err(err) => write(Level::Info, &format!("{event} is not followed: {err:?}")),
         }
      }
      if hooks.is_empty() {
         return Err("This Discord version doesn't share voice updates with plugins".to_owned());
      }
      let friends = cache::friends().await.unwrap_or_default();
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.options = Some(load_options());
         state.friends = friends;
      });
      Ok(())
   }

   async fn gateway_event(_tag: u32, payload: &Payload) {
      let changes = voice::handle(&payload.event(), &payload.json());
      let mut touched = Vec::new();
      for change in &changes {
         if let Some(after) = change.after
            && let Some(guild) = after.guild
            && !touched.iter().any(|(channel, _, _)| *channel == after.channel)
         {
            touched.push((after.channel, guild, change.seeding));
         }
         if let Some(before) = change.before
            && let Some(guild) = before.guild
            && !touched.iter().any(|(channel, _, _)| *channel == before.channel)
         {
            touched.push((before.channel, guild, change.seeding));
         }
      }
      for (channel, guild, seeding) in touched {
         check(channel, guild, seeding).await;
      }
   }

   async fn setting_changed(_key: String, _value: SettingValue) {
      STATE.with_borrow_mut(|state| {
         state.options = Some(load_options());
         state.learned.clear();
      });
   }
}
