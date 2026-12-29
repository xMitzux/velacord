use velacord_sdk::ToJson as _;
mod clock;

use std::{
   cell::RefCell,
   collections::HashSet,
};

use velacord_sdk::{
   Tree,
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
      Method,
   },
};

const JUST_JOINED_MS: u64 = 2 * 60 * 1000;
const HIGHLIGHTS_OFF: u8 = 1;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Joined,
   Left,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Offers)]
enum MessageNotifications {
   #[offer(value = "0", label = "All messages")]
   All,
   #[offer(value = "1", label = "Only @mentions")]
   Mentions,
   #[offer(value = "2", label = "Nothing")]
   Nothing,
   #[offer(value = "3", label = "Server default")]
   ServerDefault,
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

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "guild",
      title = "Mute new servers",
      about = "A server you join is muted right away",
      usual = true
   )]
   guild:               bool,
   #[option(
      key = "messages",
      title = "Notification level",
      about = "Which messages of a new server may notify you",
      usual = MessageNotifications::ServerDefault
   )]
   messages:            MessageNotifications,
   #[option(
      key = "everyone",
      title = "Suppress @everyone and @here",
      about = "No pings from @everyone and @here in a new server",
      usual = true
   )]
   everyone:            bool,
   #[option(
      key = "role",
      title = "Suppress role @mentions",
      about = "No pings when somebody mentions one of your roles in a new server",
      usual = true
   )]
   role:                bool,
   #[option(
      key = "highlights",
      title = "Suppress highlights",
      about = "No notifications about popular messages in a new server",
      usual = true
   )]
   highlights:          bool,
   #[option(
      key = "events",
      title = "Mute new events",
      about = "No notifications when a new server plans an event",
      usual = true
   )]
   events:              bool,
   #[option(
      key = "hideMutedChannels",
      title = "Hide muted channels",
      about = "Channels you mute in a new server disappear from its channel list",
      usual = false
   )]
   hide_muted_channels: bool,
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

thread_local! {
   static DONE: RefCell<HashSet<(u64, u64)>> = RefCell::default();
   static LISTENERS: RefCell<Vec<Listener>> = const { RefCell::new(Vec::new()) };
}

fn id_in(json: &Tree, key: &str) -> Option<u64> {
   json.field(key)?.as_id()
}

fn is_marked(server: &Tree, key: &str) -> bool {
   server.field(key).and_then(|mark| mark.as_truth()) == Some(true)
}

fn owner_of(server: &Tree) -> Option<u64> {
   id_in(server, "owner_id").or_else(|| id_in(&server.at("properties")?, "owner_id"))
}

fn just_joined(server: &Tree) -> bool {
   server
      .text("joined_at")
      .and_then(|joined| clock::unix_ms(&joined))
      .is_some_and(|joined| app::clock().abs_diff(joined) <= JUST_JOINED_MS)
}

fn about_someone_else(server: &Tree, me: u64) -> bool {
   let members = server.list("members");
   let is_me = |member: &Tree| {
      let user = member
         .at("user")
         .and_then(|user| id_in(&user, "id"))
         .or_else(|| id_in(member, "user_id"));
      user == Some(me)
   };
   !members.is_empty() && !members.iter().any(is_me)
}

async fn quiet(server: u64) {
   let notifications = Notifications::from(Options::load());
   let sent = rest::send(
      Method::Patch,
      format!("/users/@me/guilds/{server}/settings"),
      Some(notifications.to_json()),
   )
   .await;
   match sent {
      Ok(response) if (200..300).contains(&response.status) => {},
      Ok(response) => {
         app::warn(&format!(
            "Discord refused the notification settings of a new server with status {}",
            response.status
         ));
      },
      Err(err) => {
         app::warn(&format!(
            "the notification settings of a new server weren't sent: {}",
            err.name()
         ));
      },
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
      LISTENERS.set(vec![
         events::listen(Hook::Joined, Event::GuildCreate, everywhere)?,
         events::listen(Hook::Left, Event::GuildDelete, everywhere)?,
      ]);
      Ok(())
   }

   async fn heard(tag: Hook, payload: &Heard) {
      let json = payload;
      let (Some(me), Some(server)) = (app::me(), id_in(&json, "id")) else {
         return;
      };
      if is_marked(&json, "lurker") || is_marked(&json, "unavailable") {
         return;
      }
      if tag == Hook::Left {
         DONE.with_borrow_mut(|done| done.remove(&(me, server)));
         return;
      }
      if owner_of(&json) == Some(me) || !just_joined(&json) || about_someone_else(&json, me) {
         return;
      }
      if DONE.with_borrow_mut(|done| done.insert((me, server))) {
         quiet(server).await;
      }
   }
}
