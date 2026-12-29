use std::{
   ffi::c_void,
   iter,
   ptr,
};

use phoenix_runtime::markup::{
   Block,
   Emoji,
   Item,
   Line,
   LineKind,
   Span,
   Style as Marks,
};

use super::{
   chrome::{
      Hsla,
      Ui,
      faded,
   },
   pictures::image_sized,
   raw::{
      ClosureTable,
      RawDiv,
      TextRef,
      argb_to_hsla,
      gpui_px,
   },
   style::{
      ALIGN_CENTER,
      DISPLAY_FLEX,
      ITALIC,
      NO_WRAP_TEXT,
      Style,
      WRAP,
   },
};
use crate::{
   accessories,
   detour::guarded,
   markup::{
      self,
      Palette,
      ReadyText,
   },
   modal,
};

const MONOSPACE: &str = "gg sans mono";
const BOLD: f32 = 700.0;
const MEDIUM: f32 = 500.0;
const CLEAR: Hsla = [0.0; 4];
const SMALLER: f32 = 0.875;

#[derive(Clone, Copy)]
struct Look {
   font:   f32,
   tall:   f32,
   color:  Hsla,
   weight: Option<f32>,
   marks:  Marks,
}

impl Look {
   const fn new(font: f32, tall: f32, color: Hsla) -> Self {
      Self {
         font,
         tall,
         color,
         weight: None,
         marks: Marks::NONE,
      }
   }

   fn of_line(kind: LineKind, color: Hsla, quiet: Hsla) -> Self {
      match kind {
         LineKind::Text => Self::new(16.0, 22.0, color),
         LineKind::Subtext => Self::new(13.0, 18.0, quiet),
         LineKind::Heading(level) => {
            let font = match level {
               1 => 24.0,
               2 => 20.0,
               _ => 16.0,
            };
            Self {
               weight: Some(BOLD),
               ..Self::new(font, font * 1.375, color)
            }
         },
      }
   }

   fn marked(self, marks: Marks, palette: &Palette) -> Self {
      let either = |mark, new, otherwise| if marks.has(mark) { new } else { otherwise };
      Self {
         font: self.font * either(Marks::CODE, SMALLER, 1.0),
         color: if marks.has(Marks::LINK) {
            palette.link
         } else {
            self.color
         },
         weight: if marks.has(Marks::BOLD) {
            Some(BOLD)
         } else {
            self.weight
         },
         marks: self.marks.with(marks),
         ..self
      }
   }

   const fn colored(self, color: Hsla) -> Self {
      Self { color, ..self }
   }

   fn wear(&self, s: &Style, scaled: impl Fn(f32) -> u64) {
      s.length(s.at.text.size, scaled(self.font));
      s.length(s.at.text.line_height, scaled(self.tall));
      s.hsla(s.at.text.color, self.color);
      s.weight(self.weight);
      let marked = |mark| self.marks.has(mark);
      if let Some(field) = s.at.text.slant.filter(|_| marked(Marks::ITALIC)) {
         s.set(field, ITALIC);
      }
      let lines = [
         (Marks::UNDERLINE, s.at.text.underline),
         (Marks::STRIKE, s.at.text.strike),
      ];
      for (mark, line) in lines {
         if let Some(line) = line.filter(|_| marked(mark)) {
            s.text_line(line, 1.0);
         }
      }
      if marked(Marks::CODE) {
         s.shared_string(s.at.text.family, TextRef::from_static(MONOSPACE));
      }
   }
}

#[derive(Clone, Copy)]
struct Spoiler {
   key:  u64,
   open: bool,
}

struct Painter<'a> {
   ui:       &'a Ui,
   prepared: &'a ReadyText,
   palette:  Palette,
   message:  u64,
   color:    Hsla,
}

pub(super) fn draw(ui: &Ui, prepared: &ReadyText, message: u64, color: Option<u32>) -> RawDiv {
   let palette = markup::palette();
   let painter = Painter {
      ui,
      prepared,
      palette,
      message,
      color: color.map_or(palette.muted, argb_to_hsla),
   };
   let mut column = ui.stack(2.0);
   let mut quote = None;
   for (number, block) in prepared.markup.blocks.iter().enumerate() {
      let (drawn, is_quote) = match block {
         Block::Line(line) => (painter.line(line, number), line.quote),
         Block::Code { text, quote } => (painter.code(text), *quote),
      };
      let Some(drawn) = drawn else {
         continue;
      };
      if is_quote {
         let before = quote.take().unwrap_or_else(|| painter.quote());
         quote = Some(before.with(drawn));
      } else {
         column = column.with_all(quote.take()).with(drawn);
      }
   }
   column.with_all(quote)
}

impl Painter<'_> {
   fn scaled(&self, pixels: f32) -> u64 {
      self.ui.scaled(pixels * SMALLER)
   }

   fn text(&self, text: &str, look: &Look, wraps: bool) -> Option<RawDiv> {
      let element = self.ui.kit.text(text)?;
      let div = self.ui.kit.div().styled(|s| {
         look.wear(s, |pixels| self.scaled(pixels));
         if !wraps {
            s.shrink(0.0);
            s.set(s.at.text.wrap, NO_WRAP_TEXT);
         }
      });
      div.holding(element)
   }

   fn quote(&self) -> RawDiv {
      self.ui.stack(2.0).styled(|s| {
         s.length(s.at.border.widths[3], gpui_px(4.0));
         s.hsla(s.at.border.color, self.palette.quote);
         s.length(s.at.padding[3], gpui_px(12.0));
      })
   }

   fn code(&self, text: &str) -> Option<RawDiv> {
      let look = Look {
         marks: Marks::CODE,
         ..Look::new(14.0, 18.0, self.palette.text)
      };
      let mut block = self.ui.stack(0.0).styled(|s| {
         s.solid_background(self.palette.code_bg);
         s.outline(self.palette.border);
         s.round(4.0);
         s.pad(8.0);
      });
      for line in text.lines() {
         let line = if line.is_empty() { " " } else { line };
         block = block.with(self.text(line, &look, false)?);
      }
      Some(block)
   }

   fn line(&self, line: &Line, number: usize) -> Option<RawDiv> {
      const INDENT: f32 = 20.0;
      let look = Look::of_line(line.kind, self.color, self.palette.muted);
      match line.spans.as_slice() {
         [] => return self.text(" ", &look, false),
         [
            Span {
               item: Item::Text(text),
               style,
            },
         ] if line.bullet == 0 && style.is_plain() => return self.text(text, &look, true),
         _ => {},
      }
      let row = self.ui.kit.div().styled(|s| {
         s.set(s.at.display, DISPLAY_FLEX);
         s.set(s.at.flex.wrap, WRAP);
         s.set(s.at.flex.align, ALIGN_CENTER);
      });
      let bullet = line.bullet.checked_sub(1).and_then(|level| {
         let indent = f32::from(level).mul_add(INDENT, 4.0);
         let bullet = self.text("\u{2022}\u{a0}\u{a0}", &look, false)?;
         Some(bullet.styled(|s| s.length(s.at.padding[3], gpui_px(indent))))
      });
      let spans = line.spans.iter().enumerate();
      let pieces = spans.flat_map(|(at, span)| self.span(span, &look, (number, at)));
      Some(row.with_all(bullet).with_all(pieces))
   }

   fn span(&self, span: &Span, look: &Look, (line, at): (usize, usize)) -> Vec<RawDiv> {
      let spoiler = span.style.has(Marks::SPOILER).then(|| {
         let key = markup::spoiler_key(self.message, line, at);
         let open = markup::revealed(key);
         Spoiler { key, open }
      });
      let hidden = spoiler.is_some_and(|spoiler| !spoiler.open);
      let look = look.marked(span.style, &self.palette);
      let look = if hidden { look.colored(CLEAR) } else { look };
      let pieces: Vec<RawDiv> = match &span.item {
         Item::Text(text) if span.style.has(Marks::CODE) => {
            let code = self.text(text, &look, false).map(|code| {
               code.styled(|s| {
                  s.solid_background(self.palette.code_bg);
                  s.round(4.0);
                  s.pad_xy(3.0, 0.0);
               })
            });
            code.into_iter().collect()
         },
         Item::Text(text) if spoiler.is_none() => {
            words(text)
               .filter_map(|word| self.text(word, &look, false))
               .collect()
         },
         Item::Text(text) => self.text(text, &look, false).into_iter().collect(),
         Item::Emoji(emoji) => self.emoji(emoji, &look, hidden).into_iter().collect(),
         item => self.pill(item, &look, hidden).into_iter().collect(),
      };
      match spoiler {
         Some(spoiler) => {
            pieces
               .into_iter()
               .map(|piece| self.spoiler(piece, spoiler))
               .collect()
         },
         None => pieces,
      }
   }

   fn emoji(&self, emoji: &Emoji, look: &Look, hidden: bool) -> Option<RawDiv> {
      let (pixels, source) = if self.prepared.markup.jumbo {
         (48.0, 96)
      } else {
         (22.0, 48)
      };
      let name = match emoji {
         Emoji::Custom { name, .. } => name,
         Emoji::Unicode(text) => {
            let look = Look {
               font: pixels,
               tall: look.tall.max(pixels),
               ..*look
            };
            return self.text(text, &look, false);
         },
      };
      let side = [self.scaled(pixels); 2];
      let url = emoji.url(source).filter(|_| !hidden);
      let Some(image) = url.and_then(|url| image_sized(&url, side, 0)) else {
         return self.text(&format!(":{name}:"), look, false);
      };
      let holder = self.ui.kit.div().styled(|s| {
         s.shrink(0.0);
         s.pad_xy(1.0, 0.0);
      });
      holder.holding(image)
   }

   fn pill(&self, item: &Item, look: &Look, hidden: bool) -> Option<RawDiv> {
      let mention = (self.palette.mention_fg, self.palette.mention_bg);
      let (label, (color, background)) = match item {
         Item::Mention(who) => {
            let names = &self.prepared.names;
            let own = names.color(*who).map(|rgb| {
               let color = argb_to_hsla(0xFF00_0000 | rgb);
               (color, faded(color, 0.1))
            });
            (names.label(*who), own.unwrap_or(mention))
         },
         Item::Time { secs, style } => {
            let text = markup::clock().format(*secs, *style, markup::now());
            (text, (look.color, self.palette.code_bg))
         },
         Item::Command(name) => (format!("/{name}"), mention),
         Item::Page(name) => ((*name).to_owned(), mention),
         Item::Text(_) | Item::Emoji(_) => return None,
      };
      let look = Look {
         color: if hidden { CLEAR } else { color },
         weight: Some(look.weight.map_or(MEDIUM, |weight| weight.max(MEDIUM))),
         ..*look
      };
      let pill = self.text(&label, &look, false)?;
      if hidden {
         return Some(pill);
      }
      Some(pill.styled(|s| {
         s.solid_background(background);
         s.round(3.0);
         s.pad_xy(2.0, 0.0);
      }))
   }

   fn spoiler(&self, piece: RawDiv, Spoiler { key, open }: Spoiler) -> RawDiv {
      static PRESS: ClosureTable = ClosureTable::zst(reveal as *const c_void);
      let mut piece = piece.styled(|s| {
         s.solid_background(if open {
            self.palette.spoiler_revealed
         } else {
            self.palette.spoiler_hidden
         });
         s.round(4.0);
      });
      if !open {
         super::pointing(&mut piece);
         let key = ptr::without_provenance_mut(usize::try_from(key).unwrap_or(1));
         modal::listen_mouse_down(&mut piece, key, &PRESS);
      }
      piece
   }
}

fn words(text: &str) -> impl Iterator<Item = &str> {
   let mut rest = text;
   iter::from_fn(move || {
      let mut before = None;
      let next_word = rest.char_indices().find(|&(_, letter)| {
         let is_space = letter.is_whitespace();
         let starts = before == Some(true) && !is_space;
         before = Some(is_space);
         starts
      });
      let (word, after) = rest.split_at(next_word.map_or(rest.len(), |(at, _)| at));
      rest = after;
      (!word.is_empty()).then_some(word)
   })
}

unsafe fn reveal(
   key: *const u8,
   _event: *mut u8,
   phase: u8,
   hit_area: *const c_void,
   window: *const c_void,
   _app: *mut u8,
) {
   guarded(|| {
      if phase == modal::PHASE_BUBBLE && modal::hovered(hit_area, window) {
         markup::reveal(key.addr() as u64);
         accessories::redraw();
      }
   });
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn a_word_takes_the_space_after_it_along() {
      let split = |text| words(text).collect::<Vec<_>>();
      assert_eq!(split("a bc  d "), ["a ", "bc  ", "d "]);
      assert_eq!(split("  lead"), ["  ", "lead"]);
      assert_eq!(split("one"), ["one"]);
      assert_eq!(split("\u{e4} \u{f6}"), ["\u{e4} ", "\u{f6}"]);
      assert!(split("").is_empty());
   }

   #[test]
   fn deep_headings_look_like_the_third() {
      let font = |level| Look::of_line(LineKind::Heading(level), CLEAR, CLEAR).font;
      let fonts = [1, 2, 3, 6].map(font);
      assert!(
         fonts
            .iter()
            .zip([24.0, 20.0, 16.0, 16.0])
            .all(|(one, two)| (one - two).abs() < 0.1)
      );
   }
}
