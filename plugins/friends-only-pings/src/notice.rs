use crate::{
   cache,
   velacord::plugin::{
      entities::MessageFlags,
      gateway::Payload,
      json::{
         Kind as JsonKind,
         Value,
      },
   },
};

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

pub fn guild_of(json: &Value) -> Option<u64> {
   json.get("guild_id")
      .filter(|guild| guild.kind() != JsonKind::Null)
      .and_then(|guild| guild.unsigned())
}

pub fn from_bot(json: &Value) -> bool {
   json.get("author").as_ref().is_some_and(|author| cache::truthy(author, "bot"))
      || json.get("webhook_id").is_some_and(|hook| hook.kind() != JsonKind::Null)
}

fn ids(json: &Value, key: &str) -> Vec<u64> {
   json.get(key)
      .map(|list| {
         list.items()
            .iter()
            .filter_map(|item| item.unsigned().or_else(|| cache::id(item, "id")))
            .collect()
      })
      .unwrap_or_default()
}

pub fn mentions_me(json: &Value, me: u64) -> bool {
   ids(json, "mentions").contains(&me)
}

pub fn replies_to_me(json: &Value, me: u64) -> bool {
   json.get("referenced_message")
      .and_then(|message| message.get("author"))
      .and_then(|author| cache::id(&author, "id"))
      == Some(me)
}

pub fn role_mentions(json: &Value) -> Vec<u64> {
   ids(json, "mention_roles")
}

pub fn classify(json: &Value, me: u64) -> Ping {
   if guild_of(json).is_none() {
      return match json.get("channel_type").and_then(|kind| kind.integer()) {
         Some(cache::GROUP_DM) => Ping::Group,
         _ => Ping::Direct,
      };
   }
   if mentions_me(json, me) {
      return if replies_to_me(json, me) { Ping::Reply } else { Ping::Mention };
   }
   if cache::truthy(json, "mention_everyone") {
      return Ping::Everyone;
   }
   if !role_mentions(json).is_empty() {
      return Ping::Role;
   }
   Ping::Plain
}

pub fn silence(payload: &Payload) -> bool {
   let Some(message) = payload.message() else {
      return false;
   };
   message.set_flags(message.flags() | MessageFlags::SUPPRESS_NOTIFICATIONS).is_ok()
}

pub fn already_silent(payload: &Payload) -> bool {
   payload
      .message()
      .is_some_and(|message| message.flags().contains(MessageFlags::SUPPRESS_NOTIFICATIONS))
}
