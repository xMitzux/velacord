use crate::{
   cache,
   velacord::plugin::{
      json::{
         Kind as JsonKind,
         Value,
      },
   },
};

pub fn guild_of(json: &Value) -> Option<u64> {
   json.get("guild_id")
      .filter(|guild| guild.kind() != JsonKind::Null)
      .and_then(|guild| guild.unsigned())
}

pub fn author_name(json: &Value) -> String {
   json.get("member")
      .and_then(|member| cache::text(&member, "nick"))
      .or_else(|| json.get("author").as_ref().and_then(cache::name_in))
      .unwrap_or_else(|| "Someone".to_owned())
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

pub fn preview(json: &Value, max: usize) -> String {
   let content = cache::text(json, "content").unwrap_or_default();
   let flat = content.split_whitespace().collect::<Vec<_>>().join(" ");
   if flat.is_empty() {
      let files = json.get("attachments").map(|list| list.items().len()).unwrap_or(0);
      if files > 0 {
         return cache::plural(files as u64, "file", "files");
      }
      if json.get("sticker_items").is_some_and(|list| !list.items().is_empty()) {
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
