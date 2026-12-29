use std::ops::Deref;

use velacord_sdk_macros::Named;

pub use crate::raw::velacord::api::events::{
   Listener,
   Only,
};
use crate::{
   Id,
   Trouble,
   data::{
      Message,
      Tree,
   },
   raw::velacord::api::{
      events,
      events_edit,
   },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Named)]
#[non_exhaustive]
#[named(upper)]
pub enum Event {
   CallCreate,
   CallDelete,
   ChannelCreate,
   ChannelDelete,
   ChannelUpdate,
   GuildCreate,
   GuildDelete,
   GuildEmojisUpdate,
   GuildMemberUpdate,
   GuildStickersUpdate,
   MessageCreate,
   MessageDelete,
   MessageDeleteBulk,
   MessageUpdate,
   PassiveUpdateV2,
   Ready,
   ReadySupplemental,
   RelationshipAdd,
   RelationshipRemove,
   RelationshipUpdate,
   TypingStart,
   UserSettingsProtoUpdate,
   UserUpdate,
   VoiceStateUpdate,
   VoiceStateUpdateBatch,
}

pub struct Heard {
   pub name: String,
   pub data: Tree,
}

impl Only {
   pub const ALL: Self = Self {
      author:  None,
      channel: None,
      guild:   None,
   };

   #[must_use]
   pub const fn by(author: Id) -> Self {
      Self {
         author: Some(author),
         ..Self::ALL
      }
   }

   #[must_use]
   pub const fn in_channel(channel: Id) -> Self {
      Self {
         channel: Some(channel),
         ..Self::ALL
      }
   }

   #[must_use]
   pub const fn in_guild(guild: Id) -> Self {
      Self {
         guild: Some(guild),
         ..Self::ALL
      }
   }
}

pub fn listen(
   tag: impl Into<u32>,
   event: impl AsRef<str>,
   only: Only,
) -> Result<Listener, Trouble> {
   events::listen(tag.into(), event.as_ref(), only)
}

pub fn listen_first(
   tag: impl Into<u32>,
   event: impl AsRef<str>,
   only: Only,
) -> Result<Listener, Trouble> {
   events_edit::listen_first(tag.into(), event.as_ref(), only)
}

pub fn feed(event: impl AsRef<str>, json: &str) -> Result<(), Trouble> {
   events_edit::feed(event.as_ref(), json)
}

impl Heard {
   #[must_use]
   pub fn event(&self) -> Option<Event> {
      self.name.parse().ok()
   }

   #[must_use]
   pub fn is(&self, event: Event) -> bool {
      self.name == event.name()
   }

   #[must_use]
   pub fn message(&self) -> Option<&Message> {
      let carries = self.is(Event::MessageCreate) || self.is(Event::MessageUpdate);
      carries.then_some(&self.data)
   }

   #[must_use]
   pub fn channels(&self) -> Vec<Tree> {
      match self.name.as_str() {
         "READY" => {
            let mut channels = self.data.list("guilds/*/channels");
            channels.extend(self.data.list("private_channels"));
            channels
         },
         "GUILD_CREATE" => self.data.list("channels"),
         "CHANNEL_CREATE" | "CHANNEL_UPDATE" | "THREAD_CREATE" | "THREAD_UPDATE" => {
            self.data.at("").into_iter().collect()
         },
         _ => Vec::new(),
      }
   }
}

impl Deref for Heard {
   type Target = Tree;

   fn deref(&self) -> &Tree {
      &self.data
   }
}
