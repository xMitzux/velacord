mod draw;
mod icons;
mod lenses;
mod mounts;
mod node;
mod pages;
mod panel;
mod rows;
mod taps;
mod tree;

use std::time::Duration;

use futures::channel::oneshot;
pub(crate) use icons::picture;
pub(crate) use lenses::plugin_stopped;
pub use mounts::{
   Mounted,
   menu_toggled,
   press_slot,
   pressed,
   slots,
   submitted,
};
pub(crate) use mounts::{
   hold,
   let_go,
};
pub use node::Node;
pub use pages::event as page_event;
pub use panel::UserPanel;
pub use rows::{
   Action,
   EmojiAction,
   GifAction,
   StickerAction,
   asked,
   emoji_press,
   gif_press,
   menu_asked,
   menu_children,
   menu_press,
   press,
   sticker_press,
};
pub use taps::{
   double_tapped,
   single_tapped,
   single_taps,
   voice_join,
};
use wasmtime::component::{
   Accessor,
   HasSelf,
   Resource,
};

use super::{
   Guest,
   bindings::{
      exports::velacord::plugin::ui_handler::Event as UiEvent,
      velacord::plugin::{
         types::{
            Icon,
            Place,
         },
         ui::{
            self,
            Choice,
            UiError,
         },
      },
   },
   completions::Completions,
   decorations::Decorator,
   moves,
   places,
   tabs::ProfileTab,
};
use crate::{
   MenuTarget,
   Platform,
   UiRefusal,
   permissions::url_host,
   platform::BannerPicture,
};

pub(crate) const fn refusal(refused: UiRefusal) -> UiError {
   match refused {
      UiRefusal::Failed => UiError::Failed,
      UiRefusal::NotFoundInThisBuild => UiError::NotFoundInThisBuild,
      UiRefusal::NotOnThisPlatform => UiError::NotOnThisPlatform,
   }
}

pub(crate) fn platform() -> Result<&'static dyn Platform, UiError> {
   crate::platform().ok_or(UiError::NotOnThisPlatform)
}

impl ui::Host for Guest {
   fn mount(&mut self, slot: String, root: Resource<Node>) -> Result<Resource<Mounted>, UiError> {
      self.mount_button(&slot, &root)
   }

   fn add_shortcut(
      &mut self,
      tag: u32,
      shortcut: ui::Shortcut,
   ) -> Result<Resource<Mounted>, UiError> {
      self.mount_shortcut(tag, shortcut)
   }

   fn set_folder_icon(&mut self, folder: u64, url: String) -> Result<Resource<Mounted>, UiError> {
      self.mount_folder_icon(folder, &url)
   }

   fn add_user_panel(&mut self, panel: Option<ui::Panel>) -> Result<Resource<UserPanel>, UiError> {
      self.new_panel(panel)
   }

   fn add_single_tap(&mut self, tag: u32) -> Result<Resource<Mounted>, UiError> {
      self.hook_taps(tag, true, None)
   }

   fn add_double_tap(&mut self, tag: u32) -> Result<Resource<Mounted>, UiError> {
      self.hook_taps(tag, false, None)
   }

   fn add_double_tap_with_modifier(
      &mut self,
      tag: u32,
      modifier: Option<ui::TapModifier>,
   ) -> Result<Resource<Mounted>, UiError> {
      self.hook_taps(tag, false, modifier)
   }

   fn hook_voice_join_requests(&mut self, tag: u32) -> Result<Resource<Mounted>, UiError> {
      self.hook_voice_joins(tag)
   }

   fn open_page(
      &mut self,
      title: String,
      root: Resource<Node>,
   ) -> Result<Resource<Mounted>, UiError> {
      self.show_page(title, &root, None)
   }

   fn open_dialog(
      &mut self,
      dialog: ui::Dialog,
      root: Resource<Node>,
      footer: Option<Resource<Node>>,
   ) -> Result<Resource<Mounted>, UiError> {
      self.show_dialog(dialog, &root, footer.as_ref())
   }

   fn decorate(
      &mut self,
      tag: u32,
      place: String,
      priority: i32,
   ) -> Result<Resource<Decorator>, UiError> {
      self.decorate_place(tag, &place, priority)
   }

   fn add_profile_section(
      &mut self,
      tag: u32,
      title: String,
      priority: i32,
   ) -> Result<Resource<Decorator>, UiError> {
      self.decorate_profile(tag, title, priority)
   }

   fn add_profile_tab(
      &mut self,
      tag: u32,
      title: String,
      priority: i32,
   ) -> Result<Resource<ProfileTab>, UiError> {
      self.new_tab(tag, title, priority)
   }

   fn add_message_action(
      &mut self,
      tag: u32,
      action: ui::MessageAction,
   ) -> Result<Resource<Action>, UiError> {
      self.add_menu_row(tag, MenuTarget::Message, action)
   }

   fn add_menu_action(
      &mut self,
      tag: u32,
      target: ui::MenuTarget,
      action: ui::MenuAction,
   ) -> Result<Resource<Action>, UiError> {
      self.add_menu_row(tag, target.into(), action)
   }

   fn add_place_action(
      &mut self,
      tag: u32,
      place: ui::MenuPlace,
      action: ui::MenuAction,
   ) -> Result<Resource<Action>, UiError> {
      self.add_menu_row(tag, place.into(), action)
   }

   fn add_role_action(
      &mut self,
      tag: u32,
      action: ui::MenuAction,
   ) -> Result<Resource<Action>, UiError> {
      self.add_menu_row(tag, MenuTarget::Role, action)
   }

   fn add_gif_action(&mut self, tag: u32, row: Choice) -> Result<Resource<GifAction>, UiError> {
      self.add_gif_row(tag, row)
   }

   fn add_emoji_action(&mut self, tag: u32, row: Choice) -> Result<Resource<EmojiAction>, UiError> {
      self.add_emoji_row(tag, row)
   }

   fn add_sticker_action(
      &mut self,
      tag: u32,
      row: Choice,
   ) -> Result<Resource<StickerAction>, UiError> {
      self.add_sticker_row(tag, row)
   }

   fn add_completions(
      &mut self,
      rows: Vec<ui::Completion>,
   ) -> Result<Resource<Completions>, UiError> {
      self.complete(rows)
   }

   fn current_place(&mut self) -> Place {
      places::here()
   }

   fn insert_composer(&mut self, text: String) -> Result<(), UiError> {
      platform()?.insert_composer(&text).map_err(refusal)
   }

   fn open_url(&mut self, url: String) -> Result<(), UiError> {
      if !self.plugin.permissions.link(&url) {
         return Err(UiError::Refused);
      }
      platform()?.open_url(&url).map_err(refusal)
   }

   fn copy(&mut self, text: String) {
      let copied = crate::platform().map_or(Ok(()), |platform| platform.copy(&text));
      if let Err(refused) = copied {
         log::warn!("[{}] copy: {refused:?}", self.plugin.name);
      }
   }

   fn toast(&mut self, text: String) {
      crate::toast(&text);
   }

   fn notify(&mut self, title: String, body: Option<String>, sticky: bool) {
      if let Some(platform) = crate::platform() {
         platform.banner(&self.plugin.name, &title, body.as_deref(), sticky, None);
      }
   }

   fn notify_picture(
      &mut self,
      title: String,
      body: Option<String>,
      sticky: bool,
      url: String,
      shape: ui::PictureShape,
   ) {
      let plugin = &self.plugin;
      let allowed = url.starts_with("https://") && plugin.permissions.image(&url);
      if !allowed {
         let host = url_host(&url);
         log::warn!(
            "[{}] notify: no picture from {}",
            plugin.name,
            host.as_deref().unwrap_or("that URL")
         );
      }
      let picture = allowed.then(|| {
         BannerPicture {
            url:   &url,
            round: matches!(shape, ui::PictureShape::Circle),
         }
      });
      if let Some(platform) = crate::platform() {
         platform.banner(&plugin.name, &title, body.as_deref(), sticky, picture);
      }
   }

   fn set_image_zoom(&mut self, lens: Option<ui::ZoomLens>) -> bool {
      lenses::zoom(&self.plugin.name, lens.as_ref())
   }

   fn image_zoom_lens(&mut self) -> Option<ui::ZoomLens> {
      lenses::current_zoom()
   }

   fn set_volume_boost(&mut self, factor: f32) -> bool {
      lenses::louder(&self.plugin.name, factor)
   }

   fn set_picker(&mut self, active: bool) -> bool {
      crate::platform().is_some_and(|platform| platform.set_picker(active))
   }

   fn show_picked_areas(&mut self, shown: bool) {
      if let Some(platform) = crate::platform() {
         platform.show_picked_areas(shown);
      }
   }

   fn clear_picked_areas(&mut self) {
      if let Some(platform) = crate::platform() {
         platform.clear_picked_areas();
      }
   }

   fn set_blurred(&mut self, message: u64, blurred: bool) {
      if let Some(platform) = crate::platform() {
         platform.set_blurred(message, blurred);
      }
   }
}

const LONGEST_WAIT: u32 = 3_600_000;

pub(crate) fn wait(ms: u32) -> Duration {
   Duration::from_millis(ms.min(LONGEST_WAIT).into())
}

impl<T: Send> ui::HostWithStore<T> for HasSelf<Guest> {
   async fn place_moved(_: &Accessor<T, Self>, ms: u32) {
      moves::next(wait(ms)).await;
   }

   async fn choose(
      accessor: &Accessor<T, Self>,
      title: Option<String>,
      message: Option<String>,
      options: Vec<Choice>,
   ) -> Option<u32> {
      let options = accessor.with(|mut access| {
         let guest = access.get();
         (!guest.blocking).then(|| guest.choices(options).ok())
      })??;
      let platform = crate::platform()?;
      let (answer, answered) = oneshot::channel();
      let asking = std::thread::Builder::new().name("velacord-wasm-choose".to_owned());
      let asking = asking.spawn(move || {
         let picked = platform.choose(title.as_deref(), message.as_deref(), &options);
         let picked = picked.unwrap_or_else(|refused| {
            log::warn!("choose: {:?}", refusal(refused));
            None
         });
         if answer.send(picked).is_err() {
            log::debug!("choose: the plugin was gone before the answer");
         }
      });
      asking.ok()?;
      answered.await.ok()?
   }
}
