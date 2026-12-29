pub use crate::raw::velacord::api::{
   menus::{
      Emoji,
      Entry,
      Gif,
      Menu,
      Row,
      Sticker,
      Subject,
   },
   view::Choice,
};
use crate::{
   Tree,
   Trouble,
   raw::velacord::api::menus,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum On {
   Person,
   Channel,
   Guild,
}

impl From<On> for Menu {
   fn from(on: On) -> Self {
      match on {
         On::Person => Self::Person,
         On::Channel => Self::Channel,
         On::Guild => Self::Guild,
      }
   }
}

impl Sticker {
   pub const PNG: u8 = 1;
   pub const APNG: u8 = 2;
   pub const LOTTIE: u8 = 3;
   pub const GIF: u8 = 4;

   #[must_use]
   pub fn of(tree: &Tree) -> Option<Self> {
      Some(Self {
         id:     tree.id("id")?,
         name:   tree.text("name")?,
         format: u8::try_from(tree.whole("format_type")?).ok()?,
      })
   }
}

impl Row {
   #[must_use]
   pub const fn of(face: Choice) -> Self {
      Self {
         face,
         order: 0,
         asks_first: false,
         children: Vec::new(),
      }
   }
}

pub fn add(tag: impl Into<u32>, menu: impl Into<Menu>, row: &Row) -> Result<Entry, Trouble> {
   menus::add(tag.into(), menu.into(), row)
}
