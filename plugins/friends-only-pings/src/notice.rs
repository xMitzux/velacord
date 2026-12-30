use velacord_sdk::{
   Tree,
   data::{
      self,
      mark,
   },
   events::Heard,
   names,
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

pub fn from_bot(json: &Tree) -> bool {
   json.by_bot()
      || json
         .at("webhook_id")
         .is_some_and(|hook| hook.sort() != data::Kind::Nothing)
}

pub fn mentions_me(json: &Tree, me: u64) -> bool {
   json.people("mentions").contains(&me)
}

pub fn replies_to_me(json: &Tree, me: u64) -> bool {
   json
      .at("referenced_message")
      .and_then(|message| message.at("author"))
      .and_then(|author| author.id("id"))
      == Some(me)
}

pub fn role_mentions(json: &Tree) -> Vec<u64> {
   json.ids("mention_roles")
}

pub fn classify(json: &Tree, me: u64) -> Ping {
   if json.guild().is_none() {
      return match json.whole("channel_type") {
         Some(names::GROUP_CHAT) => Ping::Group,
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
   if json.yes("mention_everyone") {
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
