use std::iter;

use phoenix_runtime::highlight::{
   self,
   JsonKind,
   Kind,
};

use super::parts::{
   Canvas,
   NO_WRAP,
   SCROLL,
   mono_line,
   opaque,
   plate,
};
use crate::{
   gpui::{
      RawAnyElement,
      RawDiv,
      chrome::{
         Hsla,
         faded,
      },
      push_any,
      style::{
         ALIGN_START,
         NO_WRAP_TEXT,
      },
   },
   mana_theme::velacord_palette,
   selectable,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ink {
   Plain,
   Key,
   Text,
   Number,
   Truth,
   Word,
   Quiet,
}

impl Ink {
   const fn on_dark_and_light(self) -> Option<[u32; 2]> {
      Some(match self {
         Self::Plain => return None,
         Self::Key => [0x79_C0FF, 0x05_50AE],
         Self::Text => [0x7E_E787, 0x11_6329],
         Self::Number => [0xFF_A657, 0x95_3800],
         Self::Truth => [0xD2_A8FF, 0x66_39BA],
         Self::Word => [0xFF_7B72, 0xCF_222E],
         Self::Quiet => [0x8B_949E, 0x57_606A],
      })
   }

   fn color(self, plain: Hsla, is_light: bool) -> Hsla {
      self
         .on_dark_and_light()
         .map_or(plain, |inks| opaque(inks[usize::from(is_light)]))
   }
}

impl From<JsonKind> for Ink {
   fn from(kind: JsonKind) -> Self {
      match kind {
         JsonKind::Bool => Self::Truth,
         JsonKind::Key => Self::Key,
         JsonKind::Null => Self::Word,
         JsonKind::Number => Self::Number,
         JsonKind::Plain => Self::Plain,
         JsonKind::Punctuation => Self::Quiet,
         JsonKind::String => Self::Text,
      }
   }
}

impl From<Kind> for Ink {
   fn from(kind: Kind) -> Self {
      match kind {
         Kind::Comment => Self::Quiet,
         Kind::Keyword => Self::Word,
         Kind::Number => Self::Number,
         Kind::Plain => Self::Plain,
         Kind::String => Self::Text,
      }
   }
}

fn joined<'a, K: Into<Ink>>(tokens: impl IntoIterator<Item = (K, &'a str)>) -> Vec<(Ink, String)> {
   let mut pieces: Vec<(Ink, String)> = Vec::new();
   for (ink, token) in tokens {
      let ink = ink.into();
      let is_blank = |text: &str| text.trim().is_empty();
      let fitting = pieces
         .last_mut()
         .filter(|(last, text)| *last == ink || is_blank(token) || is_blank(text));
      match fitting {
         Some((last, text)) => {
            if !is_blank(token) {
               *last = ink;
            }
            text.push_str(token);
         },
         None => pieces.push((ink, token.to_owned())),
      }
   }
   pieces
}

pub struct Code<'a> {
   pub id:        &'a str,
   pub text:      &'a str,
   pub monospace: bool,
   pub highlight: bool,
}

struct Writer<'a> {
   canvas:   &'a Canvas,
   plain:    Hsla,
   is_light: bool,
   key:      u64,
}

impl Writer<'_> {
   fn text(&mut self, text: &str) -> Option<RawAnyElement> {
      if !selectable::ready() {
         return self.canvas.ui.kit.text(text);
      }
      self.key += 1;
      selectable::text(text, self.key)
   }

   fn piece(&mut self, text: &str, ink: Ink) -> Option<RawDiv> {
      let text = self.text(text)?;
      let color = ink.color(self.plain, self.is_light);
      let piece = self.canvas.div().styled(|s| {
         mono_line(s);
         s.hsla(s.at.text.color, color);
         s.shrink(0.0);
      });
      piece.holding(text)
   }

   fn pieces(&mut self, line: &str, is_json: bool) -> RawDiv {
      let pieces = if is_json {
         joined(highlight::json(line))
      } else {
         joined(highlight::code(line))
      };
      let row = self.canvas.ui.row(0.0).styled(|s| {
         s.set(s.at.text.wrap, NO_WRAP_TEXT);
         s.set(s.at.flex.wrap, NO_WRAP);
      });
      row.with_all(
         pieces
            .iter()
            .filter_map(|(ink, text)| self.piece(text, *ink)),
      )
   }

   fn plain(&mut self, line: &str) -> Option<RawDiv> {
      let text = self.text(line)?;
      self.canvas.line(text, Some(self.plain), 13.0, None)
   }
}

impl Canvas {
   fn code_frame(&self, code: &Code<'_>) -> RawDiv {
      let colors = &self.ui.colors;
      let frame = self.windows.identified(self.ui.stack(1.0), code.id);
      frame.styled(|s| {
         plate(s, faded(colors.line, 0.35), faded(colors.field, 1.0));
         s.pad(12.0);
         s.set(s.at.flex.align, ALIGN_START);
         s.set(s.at.overflow.x, SCROLL);
         if let Some(restrict) = s.at.overflow.one_axis {
            s.set(restrict, 1);
         }
         if code.monospace {
            mono_line(s);
         }
      })
   }

   fn code_lines(&self, code: &Code<'_>) -> RawDiv {
      const LONGEST: usize = 600;
      const LIGHT: f32 = 0.35;
      let mut writer = Writer {
         canvas:   self,
         plain:    self.ui.colors.text,
         is_light: velacord_palette().bg_code.relative_luminance() > LIGHT,
         key:      0,
      };
      let is_json = code.highlight && highlight::looks_like_json(code.text);
      let inked = iter::repeat_n(code.highlight, LONGEST).chain(iter::repeat(false));
      let lines = code
         .text
         .split('\n')
         .zip(inked)
         .filter_map(|(line, inked)| {
            match line.strip_suffix('\r').unwrap_or(line) {
               "" => writer.piece(" ", Ink::Plain),
               line if inked => Some(writer.pieces(line, is_json)),
               line if code.monospace => writer.piece(line, Ink::Plain),
               line => writer.plain(line),
            }
         });
      self.code_frame(code).with_all(lines)
   }

   pub fn code(&self, mut around: RawDiv, code: &Code<'_>, page: u64, key: u64) -> RawDiv {
      let lines = self.code_lines(code);
      if !selectable::ready() {
         return around.with(lines);
      }
      let mut region = selectable::code_box(lines, code.id, page, key);
      push_any(&mut around, &mut region);
      around
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn blanks_and_the_same_ink_join() {
      let tokens = [
         (Ink::Plain, "  "),
         (Ink::Key, "\"k\""),
         (Ink::Quiet, ":"),
         (Ink::Plain, " "),
         (Ink::Number, "1"),
         (Ink::Number, "2"),
         (Ink::Quiet, ","),
      ];
      let wanted = [
         (Ink::Key, "  \"k\""),
         (Ink::Quiet, ": "),
         (Ink::Number, "12"),
         (Ink::Quiet, ","),
      ];
      let wanted = wanted.map(|(ink, text)| (ink, text.to_owned()));
      assert_eq!(joined(tokens), wanted);
   }

   #[test]
   fn nothing_of_a_line_is_lost() {
      let line = "let name = \"x\"; // 12 done";
      let pieces = joined(highlight::code(line));
      let whole: String = pieces.iter().map(|(_, text)| text.as_str()).collect();
      assert_eq!(whole, line);
      assert!(pieces.windows(2).all(|two| two[0].0 != two[1].0));
   }

   #[test]
   fn plain_text_takes_the_color_of_the_theme() {
      let theme = [0.1, 0.2, 0.3, 1.0];
      assert_eq!(Ink::Plain.color(theme, false), theme);
      assert_eq!(Ink::Key.color(theme, false), opaque(0x79_C0FF));
      assert_eq!(Ink::Key.color(theme, true), opaque(0x05_50AE));
   }
}
