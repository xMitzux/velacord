use std::sync::Arc;

use phoenix_runtime::{
   Decoration,
   Glyph,
   Piece,
   Rendered,
   lists::ListMark,
};
use phoenix_themes::Color;

use crate::{
   gpui,
   icons,
   markup::{
      self,
      ReadyText,
   },
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Side {
   #[default]
   Start,
   End,
}

pub struct Part<'a> {
   pub text:  &'a str,
   pub color: Option<u32>,
   pub icons: &'a [gpui::Icon],
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RenderedAccessory {
   pub side:       Side,
   pub priority:   i32,
   pub header:     bool,
   pub above:      bool,
   pub icons:      Vec<gpui::Icon>,
   pub text:       String,
   pub color:      Option<u32>,
   pub pieces:     Vec<gpui::Piece>,
   pub markup:     Option<Arc<ReadyText>>,
   pub tint:       Option<u32>,
   pub text_color: Option<u32>,
}

impl RenderedAccessory {
   pub fn from_wasm(rendered: &Rendered, side: Side) -> Self {
      const MOST_PIECES: usize = 64;

      let pieces = &rendered.pieces;
      let is_mixed = pieces.len() > 1 && pieces.iter().any(|piece| !piece.icons.is_empty());
      let pieces = pieces.iter().take(if is_mixed { MOST_PIECES } else { 0 });
      Self {
         side,
         priority: rendered.priority,
         icons: icons_of(rendered.icons()),
         text: rendered.text(),
         color: rendered.color(),
         pieces: pieces.map(Self::piece_of).collect(),
         tint: rendered.tint,
         ..Self::default()
      }
   }

   pub fn of_message(place: Decoration, rendered: &Rendered, message: u64) -> Self {
      if place == Decoration::MessageText {
         return Self {
            priority: rendered.priority,
            text_color: rendered.tint,
            ..Self::default()
         };
      }
      let above = place == Decoration::MessageContentAbove;
      let has_markup = above || place == Decoration::MessageContentMarkup;
      let markup = has_markup.then(|| markup::prepare(&rendered.text(), message));
      Self {
         header: place == Decoration::MessageHeader,
         above,
         markup: markup.flatten(),
         ..Self::from_wasm(rendered, Side::Start)
      }
   }

   pub fn piece_of(piece: &Piece) -> gpui::Piece {
      let icons = icons_of(&piece.icons);
      drawn_piece(&piece.text, piece.color, icons)
   }

   pub fn piece(&self) -> gpui::Piece {
      drawn_piece(&self.text, self.color, self.icons.clone())
   }

   pub const fn is_empty(&self) -> bool {
      self.text.is_empty() && self.icons.is_empty() && self.pieces.is_empty()
   }

   pub fn parts(&self) -> impl Iterator<Item = Part<'_>> {
      let whole = self.pieces.is_empty().then_some(Part {
         text:  &self.text,
         color: self.color,
         icons: &self.icons,
      });
      let pieces = self.pieces.iter().map(|piece| {
         Part {
            text:  &piece.text,
            color: piece.color,
            icons: &piece.icons,
         }
      });
      whole.into_iter().chain(pieces)
   }

   pub const fn has_line(&self) -> bool {
      !(self.text.is_empty() && self.pieces.is_empty())
   }

   pub fn line(self) -> gpui::Line {
      gpui::Line {
         text:   self.text,
         color:  self.color,
         markup: self.markup,
         pieces: self.pieces,
      }
   }
}

pub fn mark_piece(mark: &ListMark) -> gpui::Piece {
   mark_item(mark).piece()
}

pub fn mark_item(mark: &ListMark) -> RenderedAccessory {
   RenderedAccessory {
      priority: i32::MAX,
      text: mark.text.clone(),
      color: mark.color,
      ..RenderedAccessory::default()
   }
}

fn drawn_piece(text: &str, color: Option<u32>, icons: Vec<gpui::Icon>) -> gpui::Piece {
   gpui::Piece {
      text: text.to_owned(),
      color,
      icons,
   }
}

fn icons_of<'a>(glyphs: impl IntoIterator<Item = &'a Glyph>) -> Vec<gpui::Icon> {
   const MOST_ICONS: usize = 8;

   let glyphs = glyphs.into_iter().take(MOST_ICONS);
   glyphs.filter_map(icon_of).collect()
}

fn icon_of(glyph: &Glyph) -> Option<gpui::Icon> {
   const MOST_FRAMES: usize = 60;

   let frames = glyph.frames.iter().take(MOST_FRAMES);
   let frames = frames.map(|svg| icons::register(svg));
   let frames = frames.collect::<Option<Arc<[_]>>>()?;
   let uri = glyph.uri.as_deref();
   (!frames.is_empty()).then(|| {
      gpui::Icon {
         frames,
         frame_time: shown_for(glyph.frame_time),
         color: glyph.color,
         uri: uri.map(Arc::from),
         radius: uri.map_or(0, corner),
         tip: glyph.tip.as_deref().map(Arc::from),
      }
   })
}

fn shown_for(frame_time: u32) -> u32 {
   frame_time.clamp(16, 10_000)
}

fn corner(uri: &str) -> u8 {
   const OF_AN_AVATAR: u8 = 4;

   if uri.contains("/avatars/") {
      OF_AN_AVATAR
   } else {
      0
   }
}

pub const fn argb_to_rgba(argb: u32) -> u32 {
   let [alpha, red, green, blue] = argb.to_be_bytes();
   let is_solid = alpha == 0 && argb != 0;
   let alpha = if is_solid { u8::MAX } else { alpha };
   u32::from_be_bytes([red, green, blue, alpha])
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameInk {
   Tint(u32),
   Mix(u32),
}

impl NameInk {
   pub fn of(items: &[RenderedAccessory]) -> Option<Self> {
      let tint = last(items, |item| item.tint).map(Self::Tint);
      tint.or_else(|| last(items, |item| item.text_color).map(Self::Mix))
   }

   pub fn over(self, theme: u32) -> u32 {
      let argb = match self {
         Self::Tint(argb) => return argb_to_rgba(argb),
         Self::Mix(argb) => argb,
      };
      let [red, green, blue, share] = argb_to_rgba(argb).to_be_bytes();
      let theme = Color::from_rgba_u32(theme);
      let full = Color::rgba(red, green, blue, theme.a);
      theme.mix(full, f32::from(share) / 255.0).to_rgba_u32()
   }
}

pub fn last(
   items: &[RenderedAccessory],
   color: fn(&RenderedAccessory) -> Option<u32>,
) -> Option<u32> {
   items.iter().rev().find_map(color)
}

#[cfg(test)]
mod tests {
   use super::*;

   fn colored(tint: Option<u32>, text_color: Option<u32>) -> RenderedAccessory {
      RenderedAccessory {
         tint,
         text_color,
         ..RenderedAccessory::default()
      }
   }

   fn glyph() -> Glyph {
      Glyph {
         frames:     vec!["<svg/>".into()],
         frame_time: 0,
         color:      None,
         uri:        None,
         tip:        None,
      }
   }

   fn piece(text: &str, icons: Vec<Glyph>) -> Piece {
      Piece {
         text: text.into(),
         color: None,
         icons,
      }
   }

   #[test]
   fn an_avatar_has_round_corners_and_no_frame_is_endless() {
      assert_eq!(corner("https://a/avatars/1/b.png"), 4);
      assert_eq!(corner("https://a/emojis/1.png"), 0);
      assert_eq!([0, 16, 90, 60_000].map(shown_for), [16, 16, 90, 10_000]);
   }

   #[test]
   fn a_color_without_alpha_is_solid() {
      assert_eq!(argb_to_rgba(0xFFF2_3F43), 0xF23F_43FF);
      assert_eq!(argb_to_rgba(0x00F2_3F43), 0xF23F_43FF);
      assert_eq!(argb_to_rgba(0x8058_65F2), 0x5865_F280);
      assert_eq!(argb_to_rgba(0), 0);
   }

   #[test]
   fn a_text_color_mixes_into_the_theme_by_its_alpha() {
      let theme = 0xDBDE_E1FF;
      assert_eq!(NameInk::Mix(0x4DFF_0000).over(theme), 0xE69B_9DFF);
      assert_eq!(NameInk::Mix(0xFFFF_0000).over(theme), 0xFF00_00FF);
      assert_eq!(NameInk::Mix(0x00FF_0000).over(theme), 0xFF00_00FF);
      assert_eq!(NameInk::Mix(0xFF00_FF00).over(0x1020_3080), 0x00FF_0080);
      assert_eq!(NameInk::Tint(0xFF00_FF00).over(theme), 0x00FF_00FF);
   }

   #[test]
   fn the_last_tint_wins_over_every_text_color() {
      let items = [
         colored(Some(1), None),
         colored(Some(2), None),
         colored(None, Some(3)),
      ];
      assert_eq!(NameInk::of(&items), Some(NameInk::Tint(2)));
      assert_eq!(NameInk::of(&items[2..]), Some(NameInk::Mix(3)));
      assert_eq!(NameInk::of(&[]), None);
   }

   #[test]
   fn pieces_are_only_kept_apart_when_icons_stand_between_them() {
      let pieces_of = |pieces: Vec<Piece>| {
         let rendered = Rendered {
            pieces,
            priority: 0,
            tint: None,
         };
         RenderedAccessory::from_wasm(&rendered, Side::Start).pieces
      };
      let mixed = vec![piece("a", vec![glyph()]), piece("b", Vec::new())];
      assert_eq!(pieces_of(mixed.clone()).len(), 2);
      assert!(pieces_of(mixed[..1].to_vec()).is_empty());
      assert!(pieces_of(vec![mixed[1].clone(); 3]).is_empty());
      let many = mixed.iter().cycle().take(100).cloned();
      assert_eq!(pieces_of(many.collect()).len(), 64);
   }

   #[test]
   fn the_place_of_a_message_decides_what_an_answer_is() {
      let rendered = Rendered {
         pieces:   vec![piece("text", Vec::new())],
         priority: 3,
         tint:     Some(5),
      };
      let of = |place| RenderedAccessory::of_message(place, &rendered, 1);
      let text = of(Decoration::MessageText);
      assert_eq!(text, RenderedAccessory {
         priority: 3,
         ..colored(None, Some(5))
      });
      assert!(!text.has_line());
      let header = of(Decoration::MessageHeader);
      assert!(header.header && !header.above && header.has_line());
      assert_eq!((header.text.as_str(), header.tint), ("text", Some(5)));
      assert!(of(Decoration::MessageContentAbove).above);
      let below = of(Decoration::MessageContent);
      assert!(!below.header && !below.above && below.markup.is_none());
      let markup = of(Decoration::MessageContentMarkup);
      assert!(!markup.above && markup.markup.is_some());
   }
}
