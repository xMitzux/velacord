use serde_json::{
   Value as Json,
   json,
};
use wasmtime::component::Resource;

use super::{
   Entity,
   flags,
   parts::{
      goes,
      reads,
   },
   snowflake,
   text,
};
use crate::wasm::{
   Guest,
   bindings::velacord::plugin::entities::{
      self,
      EditError,
      MessageFlags,
      StickerFormat,
      StickerItem,
   },
};

const FORMATS: [StickerFormat; 4] = [
   StickerFormat::Png,
   StickerFormat::Apng,
   StickerFormat::Lottie,
   StickerFormat::Gif,
];

pub(crate) fn sticker_format(number: u64) -> Option<StickerFormat> {
   let at = usize::try_from(number.checked_sub(1)?).ok()?;
   FORMATS.get(at).copied()
}

const fn format_number(format: StickerFormat) -> u8 {
   match format {
      StickerFormat::Png => 1,
      StickerFormat::Apng => 2,
      StickerFormat::Lottie => 3,
      StickerFormat::Gif => 4,
   }
}

fn sticker(json: &Json) -> Option<StickerItem> {
   Some(StickerItem {
      id:     json.get("id")?.as_str()?.parse().ok()?,
      name:   json.get("name").and_then(text)?,
      format: sticker_format(json.get("format_type")?.as_u64()?)?,
   })
}

fn stickers(json: &Json) -> Option<Vec<StickerItem>> {
   Some(json.as_array()?.iter().filter_map(sticker).collect())
}

fn nonce(json: &Json) -> Option<String> {
   match json {
      Json::Number(number) => Some(number.to_string()),
      _ => text(json),
   }
}

impl entities::HostMessage for Guest {
   reads! {
      id = snowflake "id" -> u64;
      channel = snowflake "channel_id" -> u64;
      guild = snowflake "guild_id" -> u64;
      content = text "content" -> String;
      nonce = nonce "nonce" -> String;
   }

   fn author(&mut self, message: Resource<Entity>) -> Option<Resource<Entity>> {
      self.part(&message, "author")
   }

   fn referenced(&mut self, message: Resource<Entity>) -> Option<Resource<Entity>> {
      self.part(&message, "referenced_message")
   }

   fn set_content(&mut self, message: Resource<Entity>, content: String) -> Result<(), EditError> {
      self.put(&message, "content", content)
   }

   fn flags(&mut self, message: Resource<Entity>) -> MessageFlags {
      flags::MESSAGE.read(self.flag_number(&message))
   }

   fn encode_flags(&mut self, message: Resource<Entity>, value: MessageFlags) -> u64 {
      flags::MESSAGE.write(self.flag_number(&message), value)
   }

   fn set_flags(
      &mut self,
      message: Resource<Entity>,
      value: MessageFlags,
   ) -> Result<(), EditError> {
      let number = flags::MESSAGE.write(self.flag_number(&message), value);
      self.put(&message, "flags", number)
   }

   fn embeds(&mut self, message: Resource<Entity>) -> Vec<Resource<Entity>> {
      self.parts(&message, |message| message.list("embeds"))
   }

   fn attachments(&mut self, message: Resource<Entity>) -> Vec<Resource<Entity>> {
      self.parts(&message, |message| message.list("attachments"))
   }

   fn snapshots(&mut self, message: Resource<Entity>) -> Vec<Resource<Entity>> {
      self.parts(&message, |message| {
         message.list_inside("message_snapshots", "message")
      })
   }

   fn remove_embeds(
      &mut self,
      message: Resource<Entity>,
      indices: Vec<u32>,
   ) -> Result<(), EditError> {
      self.change(&message, |fields| {
         if let Some(embeds) = fields.get_mut("embeds").and_then(Json::as_array_mut) {
            let mut positions = 0u32..;
            embeds.retain(|_| positions.next().is_none_or(|at| !indices.contains(&at)));
         }
      })
   }

   fn sticker_items(&mut self, message: Resource<Entity>) -> Vec<StickerItem> {
      self
         .peek(&message, "sticker_items", stickers)
         .unwrap_or_default()
   }

   fn set_sticker_items(
      &mut self,
      message: Resource<Entity>,
      items: Vec<StickerItem>,
   ) -> Result<(), EditError> {
      let items = items.into_iter().map(|item| {
         json!({
            "id": item.id.to_string(),
            "name": item.name,
            "format_type": format_number(item.format),
         })
      });
      self.put(&message, "sticker_items", items.collect::<Vec<_>>())
   }

   fn reply_to(&mut self, message: Resource<Entity>) -> Option<u64> {
      self.peek(&message, "message_reference", |to| {
         snowflake(to.get("message_id")?)
      })
   }

   fn reply_ping(&mut self, message: Resource<Entity>) -> bool {
      let ping = self.peek(&message, "allowed_mentions", |mentions| {
         mentions.get("replied_user")?.as_bool()
      });
      ping != Some(false)
   }

   fn set_reply_ping(&mut self, message: Resource<Entity>, ping: bool) -> Result<(), EditError> {
      self.change(&message, |fields| {
         let mentions = fields.entry("allowed_mentions").or_insert(Json::Null);
         match mentions.as_object_mut() {
            Some(mentions) => drop(mentions.insert("replied_user".to_owned(), Json::Bool(ping))),
            None => *mentions = json!({ "replied_user": ping }),
         }
      })
   }

   fn detach(&mut self, message: Resource<Entity>) -> Result<Resource<Entity>, EditError> {
      let copy = self
         .view(&message)
         .and_then(Entity::copy)
         .ok_or(EditError::TooLate)?;
      self.table.push(copy).map_err(|_| EditError::TooLate)
   }

   fn json(&mut self, message: Resource<Entity>) -> wasmtime::Result<Resource<Entity>> {
      let same = self.table.get(&message)?.clone();
      Ok(self.table.push(same)?)
   }

   goes!(Entity);
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn stickers_without_a_known_format_are_left_out() {
      let list = json!([
         { "id": "1", "name": "wave", "format_type": 4 },
         { "id": "2", "name": "new", "format_type": 9 },
         { "id": 3, "name": "number", "format_type": 1 },
         { "id": "4", "name": "none", "format_type": 0 },
      ]);
      let found = stickers(&list).unwrap();
      assert_eq!(found.iter().map(|item| item.id).collect::<Vec<_>>(), [1]);
      assert!(stickers(&json!({})).is_none());
   }

   #[test]
   fn every_format_has_one_number() {
      for number in 1..=4 {
         assert_eq!(
            sticker_format(number).map(format_number).map(u64::from),
            Some(number)
         );
      }
      assert!(sticker_format(0).is_none() && sticker_format(5).is_none());
   }
}
