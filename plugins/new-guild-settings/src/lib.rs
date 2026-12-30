use std::collections::HashSet;

use velacord_sdk::{
   Hold,
   ToJson as _,
   Tree,
   app,
   clock,
   events,
   events::{
      Event,
      Heard,
      Only,
   },
   rest,
   rest::Method,
};

const JUST_JOINED_MS: u64 = 2 * 60 * 1000;
const HIGHLIGHTS_OFF: u8 = 1;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Joined,
   Left,
}

impl MessageNotifications {
   const fn level(self) -> Option<u8> {
      match self {
         Self::All => Some(0),
         Self::Mentions => Some(1),
         Self::Nothing => Some(2),
         Self::ServerDefault => None,
      }
   }
}

velacord_sdk::options! {
   guild = switch(on),
      "Mute servers you join",
      "A server you join is muted right away";

   messages = one_of MessageNotifications {
      All as "0" "All messages",
      Mentions as "1" "Only @mentions",
      Nothing as "2" "Nothing",
      *ServerDefault as "3" "Server default",
   },
      "Notification level",
      "Which messages of a new server may notify you";

   everyone = switch(on),
      "Suppress @everyone and @here",
      "No pings from @everyone and @here in a new server";

   role = switch(on),
      "No pings from roles",
      "No pings when somebody mentions one of your roles in a new server";

   highlights = switch(on),
      "Suppress highlights",
      "No notifications about popular messages in a new server";

   events = switch(on),
      "Mute their events too",
      "No notifications when a new server plans an event";

   hide_muted_channels = switch(off),
      "Hide muted channels",
      "Channels you mute in a new server disappear from its channel list";
}

#[derive(velacord_sdk::ToJson)]
struct Notifications {
   muted:                 bool,
   suppress_everyone:     bool,
   suppress_roles:        bool,
   mute_scheduled_events: bool,
   hide_muted_channels:   bool,
   #[json(leave_out)]
   notify_highlights:     Option<u8>,
   #[json(leave_out)]
   message_notifications: Option<u8>,
}

impl From<Options> for Notifications {
   fn from(options: Options) -> Self {
      Self {
         message_notifications: options.messages.level(),
         notify_highlights:     options.highlights.then_some(HIGHLIGHTS_OFF),
         hide_muted_channels:   options.hide_muted_channels,
         mute_scheduled_events: options.events,
         suppress_roles:        options.role,
         suppress_everyone:     options.everyone,
         muted:                 options.guild,
      }
   }
}

velacord_sdk::memory! {
   DONE: HashSet<(u64, u64)>;
}

fn whose_is(server: &Tree) -> Option<u64> {
   server
      .id("owner_id")
      .or_else(|| server.at("properties")?.id("owner_id"))
}

fn just_joined(server: &Tree) -> bool {
   server
      .text("joined_at")
      .and_then(|joined| clock::read(&joined))
      .is_some_and(|joined| app::clock().abs_diff(joined) <= JUST_JOINED_MS)
}

fn about_someone_else(server: &Tree, me: u64) -> bool {
   let members = server.list("members");
   let is_me = |member: &Tree| {
      let user = member.id("user/id").or_else(|| member.id("user_id"));
      user == Some(me)
   };
   !members.is_empty() && !members.iter().any(is_me)
}

async fn quiet(server: u64) {
   let wanted = Notifications::from(Options::load()).to_json();
   let path = format!("/users/@me/guilds/{server}/settings");
   if let Err(why) = rest::finish(Method::Patch, path, Some(wanted)).await {
      app::warn(&format!("a new server keeps its notifications: {why}"));
   }
}

struct NewGuildSettings;

#[velacord_sdk::plugin(
   tags: Hook,
   options: Options,
   description: "Mutes servers the moment you join them and sets their notifications the way you like",
   version: "0.1.2",
   author: "Velacord",
   warning: "When you join a server, changes that server's notification settings on your Discord account by itself",
   enabled: false,
)]
impl Plugin for NewGuildSettings {
   async fn start() -> Result<(), String> {
      let everywhere = Only::ALL;
      events::listen(Hook::Joined, Event::GuildCreate, everywhere).hold()?;
      events::listen(Hook::Left, Event::GuildDelete, everywhere).hold()?;
      Ok(())
   }

   async fn heard(tag: Hook, payload: &Heard) {
      let json = payload;
      let (Some(me), Some(server)) = (app::me(), json.id("id")) else {
         return;
      };
      if json.yes("lurker") || json.yes("unavailable") {
         return;
      }
      if tag == Hook::Left {
         DONE.with_borrow_mut(|done| done.remove(&(me, server)));
         return;
      }
      if whose_is(&json) == Some(me) || !just_joined(&json) || about_someone_else(&json, me) {
         return;
      }
      if DONE.with_borrow_mut(|done| done.insert((me, server))) {
         quiet(server).await;
      }
   }
}
