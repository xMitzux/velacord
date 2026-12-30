mod draw;
mod icons;
mod lenses;
mod mounts;
mod node;
mod pages;
mod panel;
mod part;
mod rows;
mod taps;
mod tree;

use std::time::Duration;

use futures::channel::oneshot;
pub(crate) use icons::picture;
pub(crate) use lenses::plugin_stopped;
pub use mounts::{
   Shown,
   press_place,
   pressed,
   slots,
   submitted,
   switched_in_menu,
};
pub(crate) use mounts::{
   hold,
   release_hold,
};
pub use node::Node;
pub use pages::event as page_event;
pub(crate) use pages::redraw;
pub use panel::UserPanel;
pub use rows::{
   Entry,
   asked,
   emoji_press,
   entries_below,
   press,
   press_on_gif,
   pressed_in_menu,
   sticker_press,
   was_menu_wanted,
};
pub use taps::{
   Watch,
   gesture_of_two_taps,
   join_calls,
   single_tapped,
   single_taps,
};
pub(crate) use tree::Tree;
use wasmtime::component::{
   Accessor,
   HasSelf,
   Resource,
};

use super::{
   Guest,
   bindings::velacord::api::{
      base::Spot,
      screen::{
         Dialog,
         Host,
         HostWithStore,
         Keys,
         Note,
         Panel,
         PictureShape,
      },
      view::Choice,
   },
   composer::MOST_PASTE_BYTES,
   moves,
   places,
   tabs::Tab,
   trouble::{
      Trouble,
      platform,
   },
};
use crate::{
   permissions::host_in_url,
   platform::BannerImage,
};

impl Host for Guest {
   fn here(&mut self) -> Spot {
      places::here()
   }

   fn toast(&mut self, text: String) {
      crate::toast(&text);
   }

   fn notify(&mut self, note: Note) {
      let plugin = &self.plugin;
      let picture = note.picture.as_ref().and_then(|(url, shape)| {
         let allowed = url.starts_with("https://") && plugin.permissions.image(url);
         if !allowed {
            let host = host_in_url(url);
            log::warn!(
               "[{}] a notice comes without its picture from {}",
               plugin.name,
               host.as_deref().unwrap_or("that URL")
            );
         }
         allowed.then(|| {
            BannerImage {
               url,
               round: matches!(shape, PictureShape::Circle),
            }
         })
      });
      if let Some(platform) = crate::platform() {
         let text = note.text.as_deref();
         platform.banner(&plugin.name, &note.title, text, note.stays, picture);
      }
   }

   fn copy(&mut self, text: String) {
      let copied = crate::platform().map_or(Ok(()), |platform| platform.copy(&text));
      if let Err(refused) = copied {
         log::warn!("[{}] copy: {refused:?}", self.plugin.name);
      }
   }

   fn write(&mut self, text: String) -> Result<(), Trouble> {
      if text.len() > MOST_PASTE_BYTES {
         return Err(Trouble::Failed);
      }
      platform()?.write_in_composer(&text)?;
      Ok(())
   }

   fn open_link(&mut self, url: String) -> Result<(), Trouble> {
      if !self.plugin.permissions.link(&url) {
         return Err(Trouble::NotAllowed);
      }
      platform()?.follow_link(&url)?;
      Ok(())
   }

   fn place(&mut self, slot: String, root: Resource<Node>) -> Result<Resource<Shown>, Trouble> {
      self.put_button(&slot, &root)
   }

   fn open_page(
      &mut self,
      title: String,
      root: Resource<Node>,
   ) -> Result<Resource<Shown>, Trouble> {
      self.put_page(title, &root, None)
   }

   fn open_dialog(
      &mut self,
      dialog: Dialog,
      root: Resource<Node>,
      footer: Option<Resource<Node>>,
   ) -> Result<Resource<Shown>, Trouble> {
      self.put_up_dialog(dialog, &root, footer.as_ref())
   }

   fn shortcut(&mut self, tag: u32, keys: Keys) -> Result<Resource<Shown>, Trouble> {
      self.place_shortcut(tag, keys)
   }

   fn folder_icon(&mut self, folder: u64, url: String) -> Result<Resource<Shown>, Trouble> {
      self.mount_folder_icon(folder, &url)
   }

   fn add_tab(&mut self, tag: u32, title: String, order: i32) -> Result<Resource<Tab>, Trouble> {
      self.new_tab(tag, title, order)
   }

   fn add_panel(&mut self, panel: Option<Panel>) -> Result<Resource<UserPanel>, Trouble> {
      self.new_panel(panel)
   }
}

const LONGEST_WAIT: u32 = 3_600_000;

pub(crate) fn wait(ms: u32) -> Duration {
   Duration::from_millis(ms.min(LONGEST_WAIT).into())
}

impl<T: Send> HostWithStore<T> for HasSelf<Guest> {
   async fn moved(_: &Accessor<T, Self>, within_ms: u32) {
      moves::next(wait(within_ms)).await;
   }

   async fn ask(
      accessor: &Accessor<T, Self>,
      title: Option<String>,
      text: Option<String>,
      offers: Vec<Choice>,
   ) -> Option<u32> {
      let offers = accessor.with(|mut access| {
         let guest = access.get();
         (!guest.blocking).then(|| guest.choices(offers).ok())
      })??;
      let platform = crate::platform()?;
      let (answer, answered) = oneshot::channel();
      let asking = std::thread::Builder::new().name("velacord-wasm-choose".to_owned());
      let asking = asking.spawn(move || {
         let picked = platform.choose(title.as_deref(), text.as_deref(), &offers);
         let picked = picked.unwrap_or_else(|refused| {
            log::warn!("choose: {refused:?}");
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
