use std::sync::atomic::{
   AtomicU64,
   Ordering,
};

use serde_json::Value as Json;
use wasmtime::component::Resource;

use super::{
   UiError,
   platform,
   refusal,
   ui,
};
use crate::{
   ChoiceSpec,
   MenuTarget,
   PickedEmoji,
   PickedGif,
   PickedSticker,
   Platform,
   UiRefusal,
   WasmAction,
   WasmEmojiAction,
   WasmGifAction,
   WasmStickerAction,
   wasm::{
      Guest,
      bindings::velacord::plugin::entities::StickerItem,
      calls::{
         Registry,
         lend,
      },
      entities::{
         Document,
         Lease,
         sticker_format,
      },
      next_id,
   },
};

pub trait Spec: Clone + Send + 'static {
   fn id(&self) -> u64;
   fn all() -> &'static Registry<()>;
   fn show(&self, platform: &dyn Platform) -> Result<(), UiRefusal>;
   fn hide(&self, platform: &dyn Platform);
}

macro_rules! rows {
   ($($name:ident = $spec:ident: $show:ident, $hide:ident;)*) => {
      $(
         pub type $name = Row<$spec>;

         impl Spec for $spec {
            fn id(&self) -> u64 {
               self.id
            }

            fn all() -> &'static Registry<()> {
               static ALL: Registry<()> = Registry::new();
               &ALL
            }

            fn show(&self, platform: &dyn Platform) -> Result<(), UiRefusal> {
               platform.$show(self)
            }

            fn hide(&self, platform: &dyn Platform) {
               platform.$hide(self);
            }
         }
      )*
   };
}

rows! {
   Action = WasmAction: action_added, action_removed;
   GifAction = WasmGifAction: gif_action_added, gif_action_removed;
   EmojiAction = WasmEmojiAction: emoji_action_added, emoji_action_removed;
   StickerAction = WasmStickerAction: sticker_action_added, sticker_action_removed;
}

pub struct Row<S: Spec>(S);

impl<S: Spec> Drop for Row<S> {
   fn drop(&mut self) {
      S::all().remove(self.0.id());
      if let Some(platform) = crate::platform() {
         self.0.hide(platform);
      }
   }
}

impl Guest {
   fn add_row<S: Spec>(&mut self, tag: u32, spec: S) -> Result<Resource<Row<S>>, UiError> {
      spec.show(platform()?).map_err(refusal)?;
      S::all().add(spec.id(), self.target(tag), ());
      self.table.push(Row(spec)).map_err(|_| UiError::Failed)
   }

   pub(super) fn add_menu_row(
      &mut self,
      tag: u32,
      target: MenuTarget,
      action: ui::MenuAction,
   ) -> Result<Resource<Action>, UiError> {
      static IDS: AtomicU64 = AtomicU64::new(1);
      platform()?;
      let spec = WasmAction {
         id: IDS.fetch_add(1, Ordering::Relaxed),
         plugin: self.plugin.name.clone(),
         target,
         row: self.choice(action.row)?,
         children: self.choices(action.children)?,
         priority: action.priority,
         conditional: action.conditional,
      };
      self.add_row(tag, spec)
   }

   fn picker_row(
      &self,
      handles: bool,
      row: ui::Choice,
   ) -> Result<(u64, String, ChoiceSpec), UiError> {
      platform()?;
      if !handles {
         return Err(UiError::Refused);
      }
      Ok((next_id(), self.plugin.name.clone(), self.choice(row)?))
   }

   pub(super) fn add_gif_row(
      &mut self,
      tag: u32,
      row: ui::Choice,
   ) -> Result<Resource<GifAction>, UiError> {
      let (id, plugin, row) =
         self.picker_row(self.answers(|exports| exports.gif.is_some()), row)?;
      self.add_row(tag, WasmGifAction { id, plugin, row })
   }

   pub(super) fn add_emoji_row(
      &mut self,
      tag: u32,
      row: ui::Choice,
   ) -> Result<Resource<EmojiAction>, UiError> {
      let (id, plugin, row) =
         self.picker_row(self.answers(|exports| exports.emoji.is_some()), row)?;
      self.add_row(tag, WasmEmojiAction { id, plugin, row })
   }

   pub(super) fn add_sticker_row(
      &mut self,
      tag: u32,
      row: ui::Choice,
   ) -> Result<Resource<StickerAction>, UiError> {
      let (id, plugin, row) =
         self.picker_row(self.answers(|exports| exports.sticker.is_some()), row)?;
      self.add_row(tag, WasmStickerAction { id, plugin, row })
   }
}

macro_rules! droppable {
   ($($host:ident $name:ident;)*) => {
      $(impl ui::$host for Guest {
         fn drop(&mut self, row: Resource<$name>) -> wasmtime::Result<()> {
            self.table.delete(row)?;
            Ok(())
         }
      })*
   };
}

droppable! {
   HostAction Action;
   HostGifAction GifAction;
   HostEmojiAction EmojiAction;
   HostStickerAction StickerAction;
}

impl From<ui::MenuTarget> for MenuTarget {
   fn from(target: ui::MenuTarget) -> Self {
      match target {
         ui::MenuTarget::Guild => Self::Guild,
         ui::MenuTarget::Channel => Self::Channel,
         ui::MenuTarget::User => Self::User,
      }
   }
}

impl From<ui::MenuPlace> for MenuTarget {
   fn from(place: ui::MenuPlace) -> Self {
      match place {
         ui::MenuPlace::Folder => Self::Folder,
         ui::MenuPlace::Camera => Self::Camera,
         ui::MenuPlace::StreamQuality => Self::StreamQuality,
         ui::MenuPlace::WatchedStream => Self::WatchedStream,
      }
   }
}

const fn for_plugins(target: MenuTarget) -> Option<ui::MenuTarget> {
   match target {
      MenuTarget::Message => None,
      MenuTarget::User => Some(ui::MenuTarget::User),
      MenuTarget::Channel => Some(ui::MenuTarget::Channel),
      _ => Some(ui::MenuTarget::Guild),
   }
}

pub(super) fn shown_message(message: &str) -> Lease {
   let json = serde_json::from_str(message).unwrap_or(Json::Null);
   Lease::reading(&Document::new(json))
}

#[must_use]
pub fn asked(id: u64, message: &str) -> Option<bool> {
   let (session, tag) = WasmAction::all().reach(id)?;
   let message = shown_message(message);
   let visible = session.blocking(async |accessor, exports| {
      match &exports.ui {
         Some(handler) => {
            let call = |message| handler.call_action_visible(accessor, tag, message);
            lend(accessor, message.root(), call).await
         },
         None => Ok(false),
      }
   });
   message.end();
   visible
}

pub fn press(id: u64, child: Option<u32>, message: &str) {
   let Some((session, tag)) = WasmAction::all().reach(id) else {
      return;
   };
   let message = shown_message(message);
   session.run(Box::new(move |accessor, exports| {
      Box::pin(async move {
         let Some(handler) = &exports.ui else {
            return Ok(());
         };
         let call = |message| handler.call_on_message_action(accessor, tag, child, message);
         let done = lend(accessor, message.root(), call).await;
         message.end();
         done
      })
   }));
}

#[must_use]
pub fn menu_asked(id: u64, target: MenuTarget, on: u64) -> Option<bool> {
   let target = for_plugins(target)?;
   let (session, tag) = WasmAction::all().reach(id)?;
   session.blocking(async |accessor, exports| {
      match &exports.menu {
         Some(handler) => {
            handler
               .call_menu_action_visible(accessor, tag, target, on)
               .await
         },
         None => Ok(false),
      }
   })
}

#[must_use]
pub fn menu_children(id: u64, target: MenuTarget, on: u64) -> Option<Vec<ChoiceSpec>> {
   let target = for_plugins(target)?;
   let (session, tag) = WasmAction::all().reach(id)?;
   let rows = session.blocking(async |accessor, exports| {
      match &exports.menu {
         Some(handler) => handler.call_menu_children(accessor, tag, target, on).await,
         None => Ok(Vec::new()),
      }
   });
   Some(rows?.into_iter().map(ChoiceSpec::from).collect())
}

pub fn menu_press(id: u64, child: Option<u32>, target: MenuTarget, on: u64) {
   if let Some(target) = for_plugins(target)
      && let Some((session, tag)) = WasmAction::all().reach(id)
   {
      session.run(Box::new(move |accessor, exports| {
         Box::pin(async move {
            match &exports.menu {
               Some(handler) => {
                  handler
                     .call_on_menu_action(accessor, tag, child, target, on)
                     .await
               },
               None => Ok(()),
            }
         })
      }));
   }
}

pub fn gif_press(id: u64, gif: PickedGif) {
   let Some((session, tag)) = WasmGifAction::all().reach(id) else {
      return;
   };
   let PickedGif {
      url,
      src,
      width,
      height,
   } = gif;
   let gif = ui::PickedGif {
      url,
      src,
      width,
      height,
   };
   session.run(Box::new(move |accessor, exports| {
      Box::pin(async move {
         match &exports.gif {
            Some(handler) => handler.call_on_gif_action(accessor, tag, gif).await,
            None => Ok(()),
         }
      })
   }));
}

pub fn emoji_press(id: u64, emoji: PickedEmoji) {
   let Some((session, tag)) = WasmEmojiAction::all().reach(id) else {
      return;
   };
   let PickedEmoji { id, name, animated } = emoji;
   let emoji = ui::PickedEmoji { id, name, animated };
   session.run(Box::new(move |accessor, exports| {
      Box::pin(async move {
         match &exports.emoji {
            Some(handler) => handler.call_on_emoji_action(accessor, tag, emoji).await,
            None => Ok(()),
         }
      })
   }));
}

pub fn sticker_press(id: u64, sticker: PickedSticker) {
   let Some((session, tag)) = WasmStickerAction::all().reach(id) else {
      return;
   };
   let Some(format) = sticker_format(sticker.format_type.into()) else {
      return;
   };
   let sticker = StickerItem {
      id: sticker.id,
      name: sticker.name,
      format,
   };
   session.run(Box::new(move |accessor, exports| {
      Box::pin(async move {
         match &exports.sticker {
            Some(handler) => handler.call_on_sticker_action(accessor, tag, sticker).await,
            None => Ok(()),
         }
      })
   }));
}
