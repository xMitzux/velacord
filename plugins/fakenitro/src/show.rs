use std::{
   cell::RefCell,
   collections::{
      HashMap,
      VecDeque,
   },
};

use velacord_sdk::{
   Message,
   ToJson,
   Tree,
   Trouble,
   app,
   menus::Sticker,
};

use super::{
   Options,
   library::LIBRARY,
   links,
   links::{
      Shown,
      Wanted,
   },
};

const REMEMBERED: usize = 2048;

#[derive(Default)]
struct Turned {
   ids:   HashMap<u64, Vec<u64>>,
   order: VecDeque<u64>,
}

impl Turned {
   fn keep(&mut self, message: u64, ids: Vec<u64>) {
      if self.ids.insert(message, ids).is_some() {
         return;
      }
      self.order.push_back(message);
      if self.order.len() > REMEMBERED
         && let Some(oldest) = self.order.pop_front()
      {
         self.ids.remove(&oldest);
      }
   }
}

thread_local! {
   static TURNED: RefCell<Turned> = RefCell::new(Turned::default());
}

pub fn forget() {
   TURNED.set(Turned::default());
}

impl Options {
   const fn wanted(&self) -> Wanted {
      Wanted {
         emojis:   self.render_fake_emojis,
         stickers: self.render_fake_stickers,
         gifs:     self.render_fake_gifs,
      }
   }
}

fn checked(what: &str, done: Result<(), Trouble>) {
   if let Err(err) = done {
      app::warn(&format!("showing {what} did not work: {}", err.name()));
   }
}

fn has_preview_of(embed: &Tree, ids: &[u64]) -> bool {
   let pictures = [embed.at("image"), embed.at("thumbnail")];
   let addresses = pictures
      .iter()
      .flatten()
      .flat_map(|picture| [picture.text("url"), picture.text("proxy_url")])
      .chain([embed.text("url")]);
   shows_one_of(addresses.flatten(), ids)
}

fn shows_one_of(addresses: impl Iterator<Item = String>, ids: &[u64]) -> bool {
   addresses
      .into_iter()
      .any(|address| ids.iter().any(|id| address.contains(&format!("/{id}."))))
}

fn remove_previews(message: &Message, ids: &[u64]) {
   if ids.is_empty() {
      return;
   }
   let embeds = message.list("embeds");
   for (at, _) in embeds
      .iter()
      .enumerate()
      .rev()
      .filter(|(_, embed)| has_preview_of(embed, ids))
   {
      checked(
         "a message without its previews",
         message.cut(&format!("embeds/{at}")).map(drop),
      );
   }
}

fn sticker_json(sticker: &Sticker) -> String {
   format!(
      r#"{{"id":"{}","name":{},"format_type":{}}}"#,
      sticker.id,
      sticker.name.to_json(),
      sticker.format
   )
}

fn apply(message: &Message, shown: Shown) {
   checked("an emoji or GIF", message.put_text("content", &shown.text));
   let known = message.list("sticker_items");
   let mut there = known
      .iter()
      .filter_map(|known| known.id("id"))
      .collect::<Vec<_>>();
   let mut stickers = known
      .iter()
      .map(|known| known.json(false))
      .collect::<Vec<_>>();
   let before = stickers.len();
   for sticker in shown.stickers {
      if !there.contains(&sticker.id) {
         there.push(sticker.id);
         stickers.push(sticker_json(&sticker));
      }
   }
   if stickers.len() > before {
      checked(
         "a sticker",
         message.put("sticker_items", &format!("[{}]", stickers.join(","))),
      );
   }
   remove_previews(message, &shown.ids);
   if let Some(id) = message.id("id").filter(|_| !shown.ids.is_empty()) {
      TURNED.with_borrow_mut(|turned| turned.keep(id, shown.ids));
   }
}

fn show_one(message: &Message, wanted: Wanted) {
   if let Some(text) = message.content() {
      let shown = LIBRARY.with_borrow(|library| links::read(&text, wanted, library));
      if let Some(shown) = shown {
         apply(message, shown);
      }
      return;
   }
   let ids = message
      .id("id")
      .and_then(|id| TURNED.with_borrow(|turned| turned.ids.get(&id).cloned()));
   if let Some(ids) = ids {
      remove_previews(message, &ids);
   }
}

fn show_all(message: &Message, wanted: Wanted, skipped: Option<u64>) {
   let author = message.author();
   if skipped.is_none() || author != skipped {
      show_one(message, wanted);
   }
   for inner in message
      .at("referenced_message")
      .into_iter()
      .chain(message.list("message_snapshots/*/message"))
   {
      show_all(&inner, wanted, skipped);
   }
}

pub fn show(message: &Message, options: &Options) {
   let wanted = options.wanted();
   if wanted.anything() {
      let skipped = if options.render_own_messages {
         None
      } else {
         app::me()
      };
      show_all(message, wanted, skipped);
   }
}

pub fn show_answer(body: &Tree, options: &Options) {
   if options.wanted().anything() {
      for message in body.messages() {
         show(&message, options);
      }
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn only_the_newest_messages_are_remembered() {
      let mut turned = Turned::default();
      for message in 0..REMEMBERED as u64 + 2 {
         turned.keep(message, vec![message]);
      }
      turned.keep(5, vec![7]);
      assert_eq!(
         (turned.ids.len(), turned.order.len()),
         (REMEMBERED, REMEMBERED)
      );
      assert!(!turned.ids.contains_key(&1));
      assert_eq!(turned.ids[&2], [2]);
      assert_eq!(turned.ids[&5], [7]);
   }

   #[test]
   fn a_preview_is_found_by_its_picture() {
      let addresses =
         || ["https://cdn.discordapp.com/emojis/123.webp?size=48".to_owned()].into_iter();
      assert!(shows_one_of(addresses(), &[5, 123]));
      assert!(!shows_one_of(addresses(), &[23, 12]));
      assert!(!shows_one_of(addresses(), &[]));
   }
}
