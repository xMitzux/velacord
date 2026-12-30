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
   Icon,
   Tree,
   Trouble,
   raw::velacord::api::menus,
   stay,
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

impl Choice {
   #[must_use]
   pub fn new(label: impl Into<String>) -> Self {
      Self {
         label:  label.into(),
         icon:   None,
         danger: false,
      }
   }

   #[must_use]
   pub fn drawn(mut self, icon: Icon) -> Self {
      self.icon = Some(icon);
      self
   }

   #[must_use]
   pub fn icon(self, name: &str) -> Self {
      self.drawn(Icon::Named(name.to_owned()))
   }

   #[must_use]
   pub const fn risky_if(mut self, risky: bool) -> Self {
      self.danger = risky;
      self
   }

   #[must_use]
   pub const fn risky(self) -> Self {
      self.risky_if(true)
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

   #[must_use]
   pub fn new(label: impl Into<String>, icon: &str) -> Self {
      Self::of(Choice::new(label).icon(icon))
   }

   #[must_use]
   pub const fn risky_if(mut self, risky: bool) -> Self {
      self.face.danger = risky;
      self
   }

   #[must_use]
   pub const fn risky(self) -> Self {
      self.risky_if(true)
   }

   #[must_use]
   pub const fn at(mut self, order: i32) -> Self {
      self.order = order;
      self
   }

   #[must_use]
   pub const fn asking_if(mut self, asks_first: bool) -> Self {
      self.asks_first = asks_first;
      self
   }

   #[must_use]
   pub const fn asking(self) -> Self {
      self.asking_if(true)
   }

   #[must_use]
   pub fn with(mut self, children: Vec<Choice>) -> Self {
      self.children = children;
      self
   }
}

pub fn add(tag: impl Into<u32>, menu: impl Into<Menu>, row: &Row) -> Result<Entry, Trouble> {
   menus::add(tag.into(), menu.into(), row)
}

pub fn add_somewhere(
   tag: impl Into<u32>,
   menu: impl Into<Menu>,
   row: Row,
) -> Result<Entry, Trouble> {
   let tag = tag.into();
   let placed = add(tag, menu, &row);
   if !matches!(placed, Err(Trouble::OtherSystem)) {
      return placed;
   }
   add(tag, Menu::Message, &row.asking())
}

pub fn keep(tag: impl Into<u32>, menu: impl Into<Menu>, row: Row) -> Result<(), Trouble> {
   add_somewhere(tag, menu, row).map(stay)
}
