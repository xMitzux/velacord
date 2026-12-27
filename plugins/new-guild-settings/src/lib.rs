mod clock;

use std::{
   cell::RefCell,
   collections::HashSet,
};

use velacord::plugin::{
   discord_write::{
      Write,
      WriteMethod,
      send,
   },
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
   json::Value,
   log::{
      Level,
      write,
   },
};
use velacord_sdk::Event;

const JUST_JOINED_MS: u64 = 2 * 60 * 1000;
const HIGHLIGHTS_OFF: u8 = 1;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Joined,
   Left,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Choice)]
enum MessageNotifications {
   #[choice(value = "0", label = "All messages")]
   All,
   #[choice(value = "1", label = "Only @mentions")]
   Mentions,
   #[choice(value = "2", label = "Nothing")]
   Nothing,
   #[choice(value = "3", label = "Server default")]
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

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "guild",
      title = "Mute new servers",
      description = "A server you join is muted right away",
      default = true
   )]
   guild:               bool,
   #[setting(
      key = "messages",
      title = "Notification level",
      description = "Which messages of a new server may notify you",
      default = MessageNotifications::ServerDefault
   )]
   messages:            MessageNotifications,
   #[setting(
      key = "everyone",
      title = "Suppress @everyone and @here",
      description = "No pings from @everyone and @here in a new server",
      default = true
   )]
   everyone:            bool,
   #[setting(
      key = "role",
      title = "Suppress role @mentions",
      description = "No pings when somebody mentions one of your roles in a new server",
      default = true
   )]
   role:                bool,
   #[setting(
      key = "highlights",
      title = "Suppress highlights",
      description = "No notifications about popular messages in a new server",
      default = true
   )]
   highlights:          bool,
   #[setting(
      key = "events",
      title = "Mute new events",
      description = "No notifications when a new server plans an event",
      default = true
   )]
   events:              bool,
   #[setting(
      key = "hideMutedChannels",
      title = "Hide muted channels",
      description = "Channels you mute in a new server disappear from its channel list",
      default = false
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
   #[json(skip_if_none)]
   notify_highlights:     Option<u8>,
   #[json(skip_if_none)]
   message_notifications: Option<u8>,
}

impl From<Options> for Notifications {
   fn from(options: Options) -> Self {
      Self {
         muted:                 options.guild,
         suppress_everyone:     options.everyone,
         suppress_roles:        options.role,
         mute_scheduled_events: options.events,
         hide_muted_channels:   options.hide_muted_channels,
         notify_highlights:     options.highlights.then_some(HIGHLIGHTS_OFF),
         message_notifications: options.messages.level(),
      }
   }
}

thread_local! {
   static DONE: RefCell<HashSet<(u64, u64)>> = RefCell::default();
   static LISTENERS: RefCell<Vec<Subscription>> = const { RefCell::new(Vec::new()) };
}

fn id_in(json: &Value, key: &str) -> Option<u64> {
   json.get(key)?.unsigned()
}

fn is_marked(server: &Value, key: &str) -> bool {
   server.get(key).and_then(|mark| mark.boolean()) == Some(true)
}

fn owner_of(server: &Value) -> Option<u64> {
   id_in(server, "owner_id").or_else(|| id_in(&server.get("properties")?, "owner_id"))
}

fn just_joined(server: &Value) -> bool {
   server
      .get("joined_at")
      .and_then(|joined| joined.text())
      .and_then(|joined| clock::unix_ms(&joined))
      .is_some_and(|joined| now().abs_diff(joined) <= JUST_JOINED_MS)
}

fn about_someone_else(server: &Value, me: u64) -> bool {
   let members = server
      .get("members")
      .map(|members| members.items())
      .unwrap_or_default();
   let is_me = |member: &Value| {
      let user = member
         .get("user")
         .and_then(|user| id_in(&user, "id"))
         .or_else(|| id_in(member, "user_id"));
      user == Some(me)
   };
   !members.is_empty() && !members.iter().any(is_me)
}

async fn quiet(server: u64) {
   let notifications = Notifications::from(Options::load());
   let sent = send(Write {
      method: WriteMethod::Patch,
      path:   format!("/users/@me/guilds/{server}/settings"),
      body:   Some(notifications.to_json()),
   })
   .await;
   match sent {
      Ok(response) if (200..300).contains(&response.status) => {},
      Ok(response) => {
         write(
            Level::Warn,
            &format!(
               "Discord refused the notification settings of a new server with status {}",
               response.status
            ),
         );
      },
      Err(err) => {
         write(
            Level::Warn,
            &format!(
               "the notification settings of a new server weren't sent: {}",
               err.name()
            ),
         );
      },
   }
}

struct NewGuildSettings;

#[velacord_sdk::plugin(
   tags: Hook,
   settings: Options,
   grants: [gateway, discord_write],
   description: "Mutes servers the moment you join them and sets their notifications the way you like",
   version: "0.1.1",
   author: "Velacord",
   warning: "When you join a server, changes that server's notification settings on your Discord account by itself",
   enabled: false,
)]
impl Plugin for NewGuildSettings {
   async fn init() -> Result<(), String> {
      let everywhere = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      LISTENERS.set(vec![
         subscribe(Hook::Joined.into(), Event::GuildCreate.name(), everywhere)?,
         subscribe(Hook::Left.into(), Event::GuildDelete.name(), everywhere)?,
      ]);
      Ok(())
   }

   async fn gateway_event(tag: Hook, payload: &Payload) {
      let json = payload.json();
      let (Some(me), Some(server)) = (current_user(), id_in(&json, "id")) else {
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
