use velacord_sdk::{
   Tree,
   names,
   wording,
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

pub fn preview(json: &Tree, max: usize) -> String {
   let content = json.word("content").unwrap_or_default();
   let flat = content.split_whitespace().collect::<Vec<_>>().join(" ");
   if flat.is_empty() {
      let files = json
         .at("attachments")
         .map(|list| list.items().len())
         .unwrap_or(0);
      if files > 0 {
         return wording::count(files as u64, "file", "files");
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
