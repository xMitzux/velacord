use std::sync::atomic::{
   AtomicU32,
   Ordering,
};

use wasmtime::component::Resource;

use super::{
   Guest,
   bindings::velacord::api::marks::{
      Art,
      Drawing,
      Host,
      HostMarker,
      Symbol,
   },
   calls::{
      Entry,
      Registry,
   },
   next_id,
   trouble::Trouble,
};
use crate::{
   Decoration,
   Glyph,
   Piece,
   Rendered,
   WasmMark,
};

const PLACES: [(&str, Decoration); 13] = [
   ("author-name", Decoration::AuthorName),
   ("author-role", Decoration::AuthorRole),
   ("channel-end", Decoration::ChannelEnd),
   ("channel-start", Decoration::ChannelStart),
   ("member-name", Decoration::NameSpot),
   ("mention-name", Decoration::MentionName),
   ("message-content", Decoration::MessageContent),
   ("message-content-above", Decoration::MessageContentAbove),
   ("message-content-markup", Decoration::MessageContentMarkup),
   ("message-header", Decoration::MessageHeader),
   ("message-text", Decoration::MessageText),
   ("reaction-faces", Decoration::ReactionFaces),
   ("server-tooltip", Decoration::ServerTooltip),
];

static DECORATORS: Registry<WasmMark> = Registry::new();
static DECORATED: AtomicU32 = AtomicU32::new(0);

const fn bit(decoration: Decoration) -> u32 {
   1 << decoration as u32
}

fn note_places(entries: &[Entry<WasmMark>]) {
   let places = entries
      .iter()
      .fold(0, |places, entry| places | bit(entry.what.decoration));
   DECORATED.store(places, Ordering::Release);
}

pub struct Marker(WasmMark);

impl Drop for Marker {
   fn drop(&mut self) {
      let mut entries = DECORATORS.entries();
      entries.retain(|entry| entry.id != self.0.id);
      note_places(&entries);
      drop(entries);
      if let Some(platform) = crate::platform() {
         platform.mark_removed(&self.0);
      }
   }
}

impl Guest {
   fn add_marker(
      &mut self,
      tag: u32,
      decoration: Decoration,
      priority: i32,
      title: String,
   ) -> Result<Resource<Marker>, Trouble> {
      let decorator = WasmMark {
         id: next_id(),
         plugin: self.plugin.name.clone(),
         decoration,
         priority,
         title,
      };
      let marker = self.keep(Marker(decorator.clone()))?;
      let mut entries = DECORATORS.entries();
      entries.push(Entry {
         id:     decorator.id,
         target: self.target(tag),
         what:   decorator.clone(),
      });
      note_places(&entries);
      drop(entries);
      if let Some(platform) = crate::platform() {
         platform.mark_added(&decorator);
      }
      Ok(marker)
   }
}

impl Host for Guest {
   fn add(&mut self, tag: u32, where_: String, order: i32) -> Result<Resource<Marker>, Trouble> {
      let known = PLACES.iter().find(|(name, _)| *name == where_);
      let &(_, decoration) = known.ok_or(Trouble::OtherBuild)?;
      self.add_marker(tag, decoration, order, String::new())
   }

   fn add_section(
      &mut self,
      tag: u32,
      title: String,
      order: i32,
   ) -> Result<Resource<Marker>, Trouble> {
      self.add_marker(tag, Decoration::ProfileSection, order, title)
   }
}

impl HostMarker for Guest {
   fn refresh(&mut self, marker: Resource<Marker>, about: Option<u64>) {
      let marker = self.table.get(&marker);
      if let (Ok(Marker(decorator)), Some(platform)) = (marker, crate::platform()) {
         platform.redecorate(decorator, about);
      }
   }

   fn drop(&mut self, marker: Resource<Marker>) -> wasmtime::Result<()> {
      self.table.delete(marker)?;
      Ok(())
   }
}

#[must_use]
pub fn active(decoration: Decoration) -> bool {
   DECORATED.load(Ordering::Acquire) & bit(decoration) != 0
}

struct Skipped;

#[must_use]
pub fn render(decoration: Decoration, id: u64) -> Vec<Rendered> {
   render_tried(decoration, id).0
}

#[must_use]
pub fn render_tried(decoration: Decoration, id: u64) -> (Vec<Rendered>, bool) {
   let decorators = {
      let entries = DECORATORS.entries();
      let here = entries
         .iter()
         .filter(|entry| entry.what.decoration == decoration);
      here.map(|entry| entry.id).collect::<Vec<_>>()
   };
   let mut missed = false;
   let mut drawn = Vec::new();
   for decorator in decorators {
      match draw(decorator, id) {
         Ok(rendered) => drawn.extend(rendered),
         Err(Skipped) => missed = true,
      }
   }
   drawn.sort_by_key(|rendered| rendered.priority);
   (drawn, missed)
}

#[must_use]
pub fn render_one(decorator: u64, id: u64) -> Option<Rendered> {
   draw(decorator, id).ok().flatten()
}

fn draw(decorator: u64, id: u64) -> Result<Option<Rendered>, Skipped> {
   let (target, priority, decoration) = {
      let entries = DECORATORS.entries();
      let entry = entries
         .iter()
         .find(|entry| entry.id == decorator)
         .ok_or(Skipped)?;
      (
         entry.target.clone(),
         entry.what.priority,
         entry.what.decoration,
      )
   };
   let Some((session, tag)) = target.reach() else {
      return Ok(None);
   };
   let answer = session.blocking(async |accessor, exports| {
      match &exports.draw {
         Some(handler) => handler.call_draw(accessor, tag, id).await,
         None => Ok(None),
      }
   });
   let answer = answer.ok_or(Skipped)?;
   Ok(answer.and_then(|answer| shown(answer, decoration, priority)))
}

fn shown(drawing: Drawing, decoration: Decoration, priority: i32) -> Option<Rendered> {
   let tint = drawing.wash;
   let recolors = decoration == Decoration::MentionName && tint.is_some();
   let mut pieces = Vec::with_capacity(drawing.pieces.len());
   for piece in drawing.pieces {
      let empty = piece.text.is_empty() && piece.symbols.is_empty();
      if !empty || (recolors && piece.color.is_some()) {
         pieces.push(Piece {
            text:  piece.text,
            color: piece.color,
            icons: piece.symbols.into_iter().map(Into::into).collect(),
         });
      }
   }
   (tint.is_some() || !pieces.is_empty()).then_some(Rendered {
      priority,
      pieces,
      tint,
   })
}

const TIP: &str = "#velacord-tip=";
const LONGEST_TIP: usize = 300;

fn picture_and_tip(given: &str) -> (Option<String>, Option<String>) {
   let Some((picture, tip)) = given.split_once(TIP) else {
      return (Some(given.to_owned()), None);
   };
   let (picture, tip) = (picture.trim(), tip.trim());
   let tip = &tip[..tip.floor_char_boundary(LONGEST_TIP)];
   let kept = |text: &str| Some(text.to_owned()).filter(|text| !text.is_empty());
   (kept(picture), kept(tip))
}

const STILL_MS: u32 = 100;

impl From<Symbol> for Glyph {
   fn from(symbol: Symbol) -> Self {
      let (frames, frame_time) = match symbol.art {
         Art::Film(film) => (film.frames, film.frame_ms),
         Art::Still(still) => (vec![still], STILL_MS),
      };
      let (uri, tip) = symbol
         .link
         .as_deref()
         .map(picture_and_tip)
         .unwrap_or_default();
      Self {
         frames,
         frame_time,
         color: symbol.color,
         uri,
         tip,
      }
   }
}

#[cfg(test)]
mod tests {
   use super::*;
   use crate::wasm::bindings::velacord::api::marks;

   fn piece(text: &str, color: Option<u32>) -> marks::Piece {
      marks::Piece {
         text: text.to_owned(),
         symbols: Vec::new(),
         color,
      }
   }

   #[test]
   fn a_picture_link_can_carry_a_tip() {
      let split = |given: &str| {
         let (picture, tip) = picture_and_tip(given);
         (picture.unwrap_or_default(), tip.unwrap_or_default())
      };
      let pair = |picture: &str, tip: &str| (picture.to_owned(), tip.to_owned());
      assert_eq!(
         split("https://a.dev/b.png"),
         pair("https://a.dev/b.png", "")
      );
      assert_eq!(
         split("data:x #velacord-tip= Helper "),
         pair("data:x", "Helper")
      );
      assert_eq!(split("#velacord-tip=just text"), pair("", "just text"));
      assert_eq!(split("data:x#velacord-tip= "), pair("data:x", ""));
      let long = split(&format!("#velacord-tip={}", "ä".repeat(200))).1;
      assert_eq!(long, "ä".repeat(150));
   }

   #[test]
   fn empty_pieces_only_count_when_they_recolor_a_mention() {
      let drawing = |wash| {
         Drawing {
            wash,
            pieces: vec![piece("", Some(1)), piece("x", None), piece("", None)],
         }
      };
      let count = |wash, decoration| {
         shown(drawing(wash), decoration, 0).map(|rendered| rendered.pieces.len())
      };
      assert_eq!(count(Some(5), Decoration::MentionName), Some(2));
      assert_eq!(count(None, Decoration::MentionName), Some(1));
      assert_eq!(count(Some(5), Decoration::AuthorName), Some(1));
   }

   #[test]
   fn nothing_to_draw_draws_nothing() {
      let empty = |wash| {
         let pieces = Vec::new();
         shown(Drawing { wash, pieces }, Decoration::NameSpot, 3)
      };
      assert!(empty(None).is_none());
      assert_eq!(
         empty(Some(9)).map(|rendered| (rendered.priority, rendered.tint)),
         Some((3, Some(9)))
      );
   }

   #[test]
   fn every_place_has_a_bit_of_its_own() {
      let named = PLACES
         .iter()
         .fold(0, |bits, (_, decoration)| bits | bit(*decoration));
      assert_eq!((named | bit(Decoration::ProfileSection)).count_ones(), 14);
   }
}
