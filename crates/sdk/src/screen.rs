use velacord_sdk_macros::Named;

use crate::{
   Trouble,
   menus::Choice,
   raw::velacord::api::screen,
   view::Node,
};
pub use crate::{
   fixture::{
      Fixed,
      Fixture,
   },
   keys::{
      Bound,
      bind,
      hold_shortcut,
   },
   raw::velacord::api::screen::{
      Dialog,
      DialogSize,
      Keys,
      Note,
      Panel,
      PanelBar,
      PanelButton,
      PictureShape,
      Shown,
      Tab,
      UserPanel,
      add_panel,
      ask,
      copy,
      folder_icon,
      here,
      moved,
      notify,
      open_dialog,
      open_link,
      open_page,
      toast,
      write,
   },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Named)]
#[non_exhaustive]
pub enum Slot {
   AccountActions,
   ComposerActions,
   GifPicker,
   HeaderActions,
   ServerList,
   SettingsPage,
}

#[must_use]
pub fn risky_or_cancel(label: &str) -> Vec<Choice> {
   [(label, true), ("Cancel", false)]
      .map(|(label, danger)| {
         Choice {
            label: label.to_owned(),
            icon: None,
            danger,
         }
      })
      .into()
}

pub fn place(slot: impl AsRef<str>, root: &Node) -> Result<Shown, Trouble> {
   screen::place(slot.as_ref(), root)
}

pub fn shortcut(tag: impl Into<u32>, keys: &Keys) -> Result<Shown, Trouble> {
   screen::shortcut(tag.into(), keys)
}

pub fn add_tab(tag: impl Into<u32>, title: &str, order: i32) -> Result<Tab, Trouble> {
   screen::add_tab(tag.into(), title, order)
}

impl Note {
   #[must_use]
   pub fn new(title: &str, text: &str) -> Self {
      Self {
         title:   title.to_owned(),
         text:    (!text.is_empty()).then(|| text.to_owned()),
         stays:   false,
         picture: None,
      }
   }

   #[must_use]
   pub fn stay(self) -> Self {
      Self {
         stays: true,
         ..self
      }
   }

   #[must_use]
   pub fn with(self, url: &str, shape: PictureShape) -> Self {
      Self {
         picture: Some((url.to_owned(), shape)),
         ..self
      }
   }
}
