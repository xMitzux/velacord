use velacord_sdk_macros::Named;

pub use crate::raw::velacord::api::marks::{
   Art,
   Drawing,
   Film,
   Marker,
   Piece,
   Symbol,
};
use crate::{
   Trouble,
   app,
   raw::velacord::api::marks,
   recent::Recent,
};

const LAST_MESSAGES: usize = 8192;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Named)]
#[non_exhaustive]
pub enum Place {
   AuthorName,
   AuthorRole,
   ChannelEnd,
   ChannelStart,
   MemberName,
   MentionName,
   MessageContent,
   MessageContentAbove,
   MessageContentMarkup,
   MessageHeader,
   MessageText,
   ReactionFaces,
   ServerTooltip,
}

pub fn add(tag: impl Into<u32>, place: impl AsRef<str>, order: i32) -> Result<Marker, Trouble> {
   marks::add(tag.into(), place.as_ref(), order)
}

pub fn add_section(tag: impl Into<u32>, title: &str, order: i32) -> Result<Marker, Trouble> {
   marks::add_section(tag.into(), title, order)
}

impl Symbol {
   #[must_use]
   pub fn svg(svg: impl Into<String>, color: impl Into<Option<u32>>) -> Self {
      Self {
         art:   Art::Still(svg.into()),
         color: color.into(),
         link:  None,
      }
   }

   #[must_use]
   pub fn linked(mut self, link: impl Into<Option<String>>) -> Self {
      self.link = link.into();
      self
   }
}

impl Piece {
   #[must_use]
   pub fn words(text: impl Into<String>) -> Self {
      Self {
         text:    text.into(),
         symbols: vec![],
         color:   None,
      }
   }

   #[must_use]
   pub fn icons(symbols: impl IntoIterator<Item = Symbol>) -> Self {
      Self::words("").with(symbols)
   }

   #[must_use]
   pub fn tinted(mut self, color: impl Into<Option<u32>>) -> Self {
      self.color = color.into();
      self
   }

   #[must_use]
   pub fn with(mut self, symbols: impl IntoIterator<Item = Symbol>) -> Self {
      self.symbols.extend(symbols);
      self
   }
}

impl Drawing {
   #[must_use]
   pub fn row(pieces: impl IntoIterator<Item = Piece>) -> Self {
      Self {
         wash:   None,
         pieces: pieces.into_iter().collect(),
      }
   }

   #[must_use]
   pub fn words(text: impl Into<String>, color: impl Into<Option<u32>>) -> Self {
      Self::row([Piece::words(text).tinted(color)])
   }

   #[must_use]
   pub fn wash(color: impl Into<Option<u32>>) -> Self {
      Self::row([]).washed(color)
   }

   #[must_use]
   pub fn washed(mut self, color: impl Into<Option<u32>>) -> Self {
      self.wash = color.into();
      self
   }
}

pub struct Notes<T> {
   found:   Recent<Option<T>>,
   markers: Vec<Marker>,
}

impl<T> Default for Notes<T> {
   fn default() -> Self {
      Self {
         found:   Recent::at_least(LAST_MESSAGES),
         markers: vec![],
      }
   }
}

impl<T: PartialEq> Notes<T> {
   pub fn draws_at(
      &mut self,
      tag: impl Into<u32>,
      place: Place,
      order: i32,
   ) -> Result<(), Trouble> {
      add(tag, place, order).map(|marker| self.markers.push(marker))
   }

   pub fn draws_section(
      &mut self,
      tag: impl Into<u32>,
      title: &str,
      order: i32,
   ) -> Result<(), Trouble> {
      add_section(tag, title, order).map(|marker| self.markers.push(marker))
   }

   pub fn of(&mut self, id: u64, or_later: impl Into<u32>) -> Option<&T> {
      if !self.found.has(id) {
         self.found.keep(id, None);
         app::later(or_later.into(), id);
      }
      self.known(id)
   }

   pub fn known(&self, id: u64) -> Option<&T> {
      self.found.get(id)?.as_ref()
   }

   pub fn set(&mut self, id: u64, note: Option<T>) {
      let changed = self.known(id) != note.as_ref();
      self.found.keep(id, note);
      if changed {
         self.redraw(Some(id));
      }
   }

   pub fn forget(&mut self, id: u64) {
      self.found.forget(id);
   }

   pub fn start_over(&mut self) {
      self.found.clear();
      self.redraw(None);
   }

   pub fn redraw(&self, only: Option<u64>) {
      for marker in &self.markers {
         marker.refresh(only);
      }
   }
}
