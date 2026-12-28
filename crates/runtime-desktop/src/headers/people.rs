use std::sync::{
   LazyLock,
   Mutex,
};

use phoenix_runtime::{
   Decoration,
   wasm_decorates,
};
use serde::Deserialize;

use crate::{
   accessories::{
      self,
      RenderedAccessory,
   },
   answers::Answers,
   cache::BoundedCache,
   gpui::argb_to_hsla,
   known_message,
   members::{
      HEADERS,
      MIN_SNOWFLAKE,
   },
   switches::locked,
};

static AUTHORS: Answers<u64> = Answers::new("velacord-authors", find_authors);
static WITH_HEADER: LazyLock<Mutex<BoundedCache<()>>> =
   LazyLock::new(|| Mutex::new(BoundedCache::new(2048)));

#[derive(Deserialize)]
struct Message {
   author: Author,
}

#[derive(Deserialize)]
struct Author {
   id: String,
}

fn author_in(message: &str) -> Option<u64> {
   let message = serde_json::from_str::<Message>(message).ok()?;
   message.author.id.parse().ok()
}

pub fn rendered(message: u64, json: Option<&str>) {
   if message < MIN_SNOWFLAKE || !HEADERS.active() {
      return;
   }
   match json.and_then(author_in) {
      Some(author) => {
         AUTHORS.put(message, author);
         HEADERS.lookup(author);
      },
      None => {
         author_of(message);
      },
   }
}

fn author_of(message: u64) -> Option<u64> {
   let author = AUTHORS.get(message, |&author| author);
   author.filter(|&author| author != 0)
}

fn find_authors(messages: Vec<u64>) {
   for message in messages {
      if let Some(turn) = AUTHORS.turn(message)
         && let Some(author) = known_message::author(message)
         && AUTHORS.settle(message, turn, author)
         && HEADERS.lookup(author).is_some()
      {
         accessories::redraw();
      }
   }
}

pub fn active() -> bool {
   HEADERS.active() || wasm_decorates(Decoration::MessageHeader)
}

pub fn has_header(message: u64) -> bool {
   locked(&WITH_HEADER).contains_key(message)
}

pub fn items(message: u64) -> Vec<RenderedAccessory> {
   if message < MIN_SNOWFLAKE {
      return Vec::new();
   }
   let author = HEADERS.active().then(|| author_of(message)).flatten();
   let mut items = author
      .and_then(|author| HEADERS.lookup(author))
      .unwrap_or_default();
   if wasm_decorates(Decoration::MessageHeader) {
      let mut seen = locked(&WITH_HEADER);
      if !seen.contains_key(message) {
         seen.insert(message, ());
      }
      drop(seen);
      items.extend(accessories::header_items(message));
   }
   items
}

#[repr(C)]
pub struct NameColor {
   is_set: u32,
   hsla:   [f32; 4],
}

pub fn name_color() -> Option<NameColor> {
   let message = accessories::current_rendering_message_id();
   let argb = accessories::active().then(|| accessories::cached_tint(message));
   argb.flatten().map(|argb| {
      NameColor {
         is_set: 1,
         hsla:   argb_to_hsla(argb),
      }
   })
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn an_author_of_zero_is_nobody() {
      let messages = [MIN_SNOWFLAKE + 1, MIN_SNOWFLAKE + 2];
      AUTHORS.put(messages[0], 0);
      AUTHORS.put(messages[1], 7);
      assert_eq!(messages.map(author_of), [None, Some(7)]);
   }

   #[test]
   fn the_author_is_read_from_the_message() {
      let message = r#"{"id":"1","author":{"id":"1097467242263879","username":"x"}}"#;
      assert_eq!(author_in(message), Some(1_097_467_242_263_879));
      for odd in [
         "",
         "{}",
         r#"{"author":{"id":"x"}}"#,
         r#"{"author":{"id":7}}"#,
      ] {
         assert_eq!(author_in(odd), None, "{odd}");
      }
   }
}
