use velacord_sdk::{
   Tree,
   data::{
      self,
      mark,
   },
   events::Heard,
};

use crate::cache;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ping {
   Direct,
   Group,
   Mention,
   Reply,
   Everyone,
   Role,
   Plain,
}

impl Ping {
   pub const fn notifies(self) -> bool {
      !matches!(self, Self::Plain)
   }
}

pub fn guild_of(json: &Tree) -> Option<u64> {
   json
      .at("guild_id")
      .filter(|guild| guild.sort() != data::Kind::Nothing)
      .and_then(|guild| guild.as_id())
}

pub fn from_bot(json: &Tree) -> bool {
   json
      .at("author")
      .as_ref()
      .is_some_and(|author| cache::truthy(author, "bot"))
      || json
         .at("webhook_id")
         .is_some_and(|hook| hook.sort() != data::Kind::Nothing)
}

fn ids(json: &Tree, key: &str) -> Vec<u64> {
   json
      .field(key)
      .map(|list| {
         list
            .items()
            .iter()
            .filter_map(|item| item.as_id().or_else(|| cache::id(item, "id")))
            .collect()
      })
      .unwrap_or_default()
}

pub fn mentions_me(json: &Tree, me: u64) -> bool {
   ids(json, "mentions").contains(&me)
}

pub fn replies_to_me(json: &Tree, me: u64) -> bool {
   json
      .at("referenced_message")
      .and_then(|message| message.at("author"))
      .and_then(|author| cache::id(&author, "id"))
      == Some(me)
}

pub fn role_mentions(json: &Tree) -> Vec<u64> {
   ids(json, "mention_roles")
}

pub fn classify(json: &Tree, me: u64) -> Ping {
   if guild_of(json).is_none() {
      return match json.whole("channel_type") {
         Some(cache::GROUP_DM) => Ping::Group,
         _ => Ping::Direct,
      };
   }
   if mentions_me(json, me) {
      return if replies_to_me(json, me) {
         Ping::Reply
      } else {
         Ping::Mention
      };
   }
   if cache::truthy(json, "mention_everyone") {
      return Ping::Everyone;
   }
   if !role_mentions(json).is_empty() {
      return Ping::Role;
   }
   Ping::Plain
}

pub fn silence(payload: &Heard) -> bool {
   let Some(message) = payload.message() else {
      return false;
   };
   message.set_marks(message.marks() | mark::SILENT).is_ok()
}

pub fn already_silent(payload: &Heard) -> bool {
   payload
      .message()
      .is_some_and(|message| message.marked(mark::SILENT))
}
