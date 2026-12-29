use velacord_sdk::{
   Tree,
   data,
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

pub fn guild_of(json: &Tree) -> Option<u64> {
   json
      .at("guild_id")
      .filter(|guild| guild.sort() != data::Kind::Nothing)
      .and_then(|guild| guild.as_id())
}

pub fn author_name(json: &Tree) -> String {
   json
      .at("member")
      .and_then(|member| cache::text(&member, "nick"))
      .or_else(|| json.at("author").as_ref().and_then(cache::name_in))
      .unwrap_or_else(|| "Someone".to_owned())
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

pub fn preview(json: &Tree, max: usize) -> String {
   let content = cache::text(json, "content").unwrap_or_default();
   let flat = content.split_whitespace().collect::<Vec<_>>().join(" ");
   if flat.is_empty() {
      let files = json
         .at("attachments")
         .map(|list| list.items().len())
         .unwrap_or(0);
      if files > 0 {
         return cache::plural(files as u64, "file", "files");
      }
      if json
         .at("sticker_items")
         .is_some_and(|list| !list.items().is_empty())
      {
         return "a sticker".to_owned();
      }
      return "a message".to_owned();
   }
   if flat.chars().count() <= max {
      return flat;
   }
   let cut = flat.chars().take(max).collect::<String>();
   format!("{}\u{2026}", cut.trim_end())
}
