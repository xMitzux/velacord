use velacord_sdk::{
   Tree,
   data,
   wording,
};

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
