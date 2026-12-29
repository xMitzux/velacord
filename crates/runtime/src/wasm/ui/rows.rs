use std::sync::atomic::{
   AtomicU64,
   Ordering,
};

use serde_json::Value as Json;
use wasmtime::component::Resource;

use crate::{
   Denied,
   GifRow,
   MenuTarget,
   PickedEmoji,
   PickedGif,
   PickedSticker,
   Platform,
   RowLook,
   WasmAction,
   WasmEmojiAction,
   WasmStickerAction,
   wasm::{
      Guest,
      bindings::velacord::api::{
         menus::{
            Emoji,
            Gif,
            Host,
            HostEntry,
            Menu,
            Row,
            Sticker,
            Subject,
         },
         view::Choice,
      },
      calls::{
         Registry,
         hand_over,
      },
      data::{
         Document,
         Lease,
      },
      next_id,
      trouble::{
         Trouble,
         platform,
      },
   },
};

const STICKER_FORMATS: std::ops::RangeInclusive<u64> = 1..=4;

static ENTRIES: Registry<()> = Registry::new();

enum Spec {
   Action(WasmAction),
   Gif(GifRow),
   Emoji(WasmEmojiAction),
   Sticker(WasmStickerAction),
}

impl Spec {
   const fn id(&self) -> u64 {
      match self {
         Self::Action(action) => action.id,
         Self::Gif(action) => action.id,
         Self::Emoji(action) => action.id,
         Self::Sticker(action) => action.id,
      }
   }

   fn show(&self, platform: &dyn Platform) -> Result<(), Denied> {
      match self {
         Self::Action(action) => platform.action_added(action),
         Self::Gif(action) => platform.gif_row_added(action),
         Self::Emoji(action) => platform.emoji_action_added(action),
         Self::Sticker(action) => platform.sticker_action_added(action),
      }
   }

   fn hide(&self, platform: &dyn Platform) {
      match self {
         Self::Action(action) => platform.action_removed(action),
         Self::Gif(action) => platform.gif_row_removed(action),
         Self::Emoji(action) => platform.emoji_action_removed(action),
         Self::Sticker(action) => platform.sticker_action_removed(action),
      }
   }
}

pub struct Entry(Spec);

impl Drop for Entry {
   fn drop(&mut self) {
      ENTRIES.remove(self.0.id());
      if let Some(platform) = crate::platform() {
         self.0.hide(platform);
      }
   }
}

impl Guest {
   fn action(&self, target: MenuTarget, row: Row) -> Result<Spec, Trouble> {
      static IDS: AtomicU64 = AtomicU64::new(1);
      Ok(Spec::Action(WasmAction {
         id: IDS.fetch_add(1, Ordering::Relaxed),
         plugin: self.plugin.name.clone(),
         target,
         row: self.choice(row.face)?,
         children: self.choices(row.children)?,
         priority: row.order,
         conditional: row.asks_first,
      }))
   }

   fn picker_row(&self, face: Choice) -> Result<(u64, String, RowLook), Trouble> {
      if !self.answers(|exports| exports.menu.is_some()) {
         return Err(Trouble::NotAllowed);
      }
      Ok((next_id(), self.plugin.name.clone(), self.choice(face)?))
   }
}

impl Host for Guest {
   fn add(&mut self, tag: u32, menu: Menu, row: Row) -> Result<Resource<Entry>, Trouble> {
      let platform = platform()?;
      let spec = match menu {
         Menu::Message => self.action(MenuTarget::Message, row)?,
         Menu::Person => self.action(MenuTarget::User, row)?,
         Menu::Channel => self.action(MenuTarget::Channel, row)?,
         Menu::Guild => self.action(MenuTarget::Guild, row)?,
         Menu::Folder => self.action(MenuTarget::Folder, row)?,
         Menu::Role => self.action(MenuTarget::Role, row)?,
         Menu::Camera => self.action(MenuTarget::Camera, row)?,
         Menu::WatchedStream => self.action(MenuTarget::WatchedStream, row)?,
         Menu::StreamQuality => self.action(MenuTarget::StreamQuality, row)?,
         Menu::Gif => {
            let (id, plugin, row) = self.picker_row(row.face)?;
            Spec::Gif(GifRow { id, plugin, row })
         },
         Menu::Emoji => {
            let (id, plugin, row) = self.picker_row(row.face)?;
            Spec::Emoji(WasmEmojiAction { id, plugin, row })
         },
         Menu::Sticker => {
            let (id, plugin, row) = self.picker_row(row.face)?;
            Spec::Sticker(WasmStickerAction { id, plugin, row })
         },
      };
      spec.show(platform)?;
      ENTRIES.add(spec.id(), self.target(tag), ());
      self.keep(Entry(spec))
   }
}

impl HostEntry for Guest {
   fn drop(&mut self, entry: Resource<Entry>) -> wasmtime::Result<()> {
      self.table.delete(entry)?;
      Ok(())
   }
}

const fn subject(target: MenuTarget, on: u64) -> Option<Subject> {
   match target {
      MenuTarget::Message => None,
      MenuTarget::User => Some(Subject::Person(on)),
      MenuTarget::Channel => Some(Subject::Channel(on)),
      MenuTarget::Guild
      | MenuTarget::Folder
      | MenuTarget::Role
      | MenuTarget::Camera
      | MenuTarget::StreamQuality
      | MenuTarget::WatchedStream => Some(Subject::Guild(on)),
   }
}

pub(super) fn shown_message(message: &str) -> Lease {
   let json = serde_json::from_str(message).unwrap_or(Json::Null);
   Lease::reading(&Document::new(json))
}

#[must_use]
pub fn asked(id: u64, message: &str) -> Option<bool> {
   let (session, tag) = ENTRIES.reach(id)?;
   let message = shown_message(message);
   let fits = session.blocking(async |accessor, exports| {
      match &exports.menu_open {
         Some(handler) => {
            let tree = hand_over(accessor, message.root())?;
            handler
               .call_fits(accessor, tag, Subject::Message(tree))
               .await
         },
         None => Ok(true),
      }
   });
   message.end();
   fits
}

pub fn press(id: u64, child: Option<u32>, message: &str) {
   let Some((session, tag)) = ENTRIES.reach(id) else {
      return;
   };
   let message = shown_message(message);
   session.run(Box::new(move |accessor, exports| {
      Box::pin(async move {
         let Some(handler) = &exports.menu else {
            return Ok(());
         };
         let tree = hand_over(accessor, message.root())?;
         let done = handler
            .call_chosen(accessor, tag, child, Subject::Message(tree))
            .await;
         message.end();
         done
      })
   }));
}

#[must_use]
pub fn menu_asked(id: u64, target: MenuTarget, on: u64) -> Option<bool> {
   let subject = subject(target, on)?;
   let (session, tag) = ENTRIES.reach(id)?;
   session.blocking(async |accessor, exports| {
      match &exports.menu_open {
         Some(handler) => handler.call_fits(accessor, tag, subject).await,
         None => Ok(true),
      }
   })
}

#[must_use]
pub fn menu_children(id: u64, target: MenuTarget, on: u64) -> Option<Vec<RowLook>> {
   let subject = subject(target, on)?;
   let (session, tag) = ENTRIES.reach(id)?;
   let rows = session.blocking(async |accessor, exports| {
      match &exports.menu_open {
         Some(handler) => handler.call_children(accessor, tag, subject).await,
         None => Ok(Vec::new()),
      }
   });
   Some(rows?.into_iter().map(RowLook::from).collect())
}

fn chosen(id: u64, child: Option<u32>, subject: Subject) {
   let Some((session, tag)) = ENTRIES.reach(id) else {
      return;
   };
   session.run(Box::new(move |accessor, exports| {
      Box::pin(async move {
         match &exports.menu {
            Some(handler) => handler.call_chosen(accessor, tag, child, subject).await,
            None => Ok(()),
         }
      })
   }));
}

pub fn menu_press(id: u64, child: Option<u32>, target: MenuTarget, on: u64) {
   if let Some(subject) = subject(target, on) {
      chosen(id, child, subject);
   }
}

pub fn gif_press(id: u64, gif: PickedGif) {
   let PickedGif {
      width,
      height,
      src,
      url,
   } = gif;
   let gif = Gif {
      url,
      src,
      width,
      height,
   };
   chosen(id, None, Subject::Gif(gif));
}

pub fn emoji_press(id: u64, emoji: PickedEmoji) {
   let emoji = Emoji {
      id:    emoji.id,
      name:  emoji.name,
      moves: emoji.animated,
   };
   chosen(id, None, Subject::Emoji(emoji));
}

fn known_format(number: u64) -> Option<u8> {
   let known = STICKER_FORMATS.contains(&number);
   number.try_into().ok().filter(|_| known)
}

pub fn sticker_press(id: u64, sticker: PickedSticker) {
   if let Some(format) = known_format(sticker.format_type) {
      let sticker = Sticker {
         id: sticker.id,
         name: sticker.name,
         format,
      };
      chosen(id, None, Subject::Sticker(sticker));
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn every_menu_but_a_message_is_about_an_id() {
      assert!(subject(MenuTarget::Message, 1).is_none());
      assert!(matches!(
         subject(MenuTarget::User, 1),
         Some(Subject::Person(1))
      ));
      assert!(matches!(
         subject(MenuTarget::Channel, 2),
         Some(Subject::Channel(2))
      ));
      for target in [
         MenuTarget::Guild,
         MenuTarget::Folder,
         MenuTarget::Role,
         MenuTarget::Camera,
         MenuTarget::StreamQuality,
         MenuTarget::WatchedStream,
      ] {
         assert!(matches!(subject(target, 3), Some(Subject::Guild(3))));
      }
   }

   #[test]
   fn only_known_sticker_formats_reach_a_plugin() {
      let known = (0..=6).filter_map(known_format).collect::<Vec<_>>();
      assert_eq!(known, [1, 2, 3, 4]);
      assert_eq!(known_format(257), None);
   }
}
