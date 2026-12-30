use std::sync::atomic::{
   AtomicU64,
   Ordering,
};

use serde_json::Value as Json;
use wasmtime::component::Resource;

use crate::{
   ChosenGif,
   Denied,
   GifRow,
   LookOfRow,
   PickedEmoji,
   PickedSticker,
   Platform,
   PluginAction,
   WasmEmojiAction,
   WasmStickerAction,
   WhereInMenu,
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
         pass_along,
      },
      data::{
         Document,
         Lease,
      },
      next_id,
      session::{
         Call,
         Picked,
      },
      trouble::{
         Trouble,
         platform,
      },
   },
};

const STICKER_FORMATS: std::ops::RangeInclusive<u64> = 1..=4;

static ENTRIES: Registry<()> = Registry::new();

enum Spec {
   Action(PluginAction),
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
         Self::Action(action) => platform.plugin_action_came(action),
         Self::Gif(action) => platform.gif_row_added(action),
         Self::Emoji(action) => platform.emoji_action_added(action),
         Self::Sticker(action) => platform.sticker_action_added(action),
      }
   }

   fn hide(&self, platform: &dyn Platform) {
      match self {
         Self::Action(action) => platform.plugin_action_left(action),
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
   fn action(&self, target: WhereInMenu, row: Row) -> Result<Spec, Trouble> {
      static IDS: AtomicU64 = AtomicU64::new(1);
      Ok(Spec::Action(PluginAction {
         id: IDS.fetch_add(1, Ordering::Relaxed),
         plugin: self.plugin.name.clone(),
         target,
         row: self.choice(row.face)?,
         children: self.choices(row.children)?,
         priority: row.order,
         conditional: row.asks_first,
      }))
   }

   fn picker_row(&self, face: Choice) -> Result<(u64, String, LookOfRow), Trouble> {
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
         Menu::Message => self.action(WhereInMenu::Message, row)?,
         Menu::Person => self.action(WhereInMenu::User, row)?,
         Menu::Channel => self.action(WhereInMenu::Channel, row)?,
         Menu::Guild => self.action(WhereInMenu::Guild, row)?,
         Menu::Folder => self.action(WhereInMenu::Folder, row)?,
         Menu::Role => self.action(WhereInMenu::Role, row)?,
         Menu::Camera => self.action(WhereInMenu::Camera, row)?,
         Menu::WatchedStream => self.action(WhereInMenu::WatchedStream, row)?,
         Menu::StreamQuality => self.action(WhereInMenu::StreamQuality, row)?,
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
      self.release(entry)
   }
}

const fn subject(target: WhereInMenu, on: u64) -> Option<Subject> {
   match target {
      WhereInMenu::Message => None,
      WhereInMenu::User => Some(Subject::Person(on)),
      WhereInMenu::Channel => Some(Subject::Channel(on)),
      WhereInMenu::Guild
      | WhereInMenu::Folder
      | WhereInMenu::Role
      | WhereInMenu::Camera
      | WhereInMenu::StreamQuality
      | WhereInMenu::WatchedStream => Some(Subject::Guild(on)),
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
            let tree = pass_along(accessor, message.root())?;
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

fn picked(id: u64, child: Option<u32>, on: Picked) {
   if let Some((session, tag)) = ENTRIES.reach(id) {
      session.run(Call::MenuChosen { tag, child, on });
   }
}

pub fn press(id: u64, child: Option<u32>, message: &str) {
   picked(id, child, Picked::Message(shown_message(message)));
}

#[must_use]
pub fn was_menu_wanted(id: u64, target: WhereInMenu, on: u64) -> Option<bool> {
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
pub fn entries_below(id: u64, target: WhereInMenu, on: u64) -> Option<Vec<LookOfRow>> {
   let subject = subject(target, on)?;
   let (session, tag) = ENTRIES.reach(id)?;
   let rows = session.blocking(async |accessor, exports| {
      match &exports.menu_open {
         Some(handler) => handler.call_children(accessor, tag, subject).await,
         None => Ok(Vec::new()),
      }
   });
   Some(rows?.into_iter().map(LookOfRow::from).collect())
}

fn chosen(id: u64, child: Option<u32>, subject: Subject) {
   picked(id, child, Picked::Other(subject));
}

pub fn pressed_in_menu(id: u64, child: Option<u32>, target: WhereInMenu, on: u64) {
   if let Some(subject) = subject(target, on) {
      chosen(id, child, subject);
   }
}

pub fn press_on_gif(id: u64, gif: ChosenGif) {
   let ChosenGif {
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
      assert!(subject(WhereInMenu::Message, 1).is_none());
      assert!(matches!(
         subject(WhereInMenu::User, 1),
         Some(Subject::Person(1))
      ));
      assert!(matches!(
         subject(WhereInMenu::Channel, 2),
         Some(Subject::Channel(2))
      ));
      for target in [
         WhereInMenu::Guild,
         WhereInMenu::Folder,
         WhereInMenu::Role,
         WhereInMenu::Camera,
         WhereInMenu::StreamQuality,
         WhereInMenu::WatchedStream,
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
