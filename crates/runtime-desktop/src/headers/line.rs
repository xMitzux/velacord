use super::nodes::Row;
use crate::accessories::DrawnExtra;

pub const DOT: &str = " \u{b7} ";
const THIN_SPACE: &str = "\u{2009}";

impl Row<'_> {
   pub fn items(&mut self, items: &[DrawnExtra], lead: &str) {
      let parts = items.iter().flat_map(DrawnExtra::parts);
      let shown = parts.filter(|part| !part.icons.is_empty() || !part.text.is_empty());
      let mut follows_text = None;
      for part in shown {
         let is_text = part.icons.is_empty();
         let gap = match (follows_text, is_text) {
            (None, true) => Some(lead),
            (None, false) => Some(THIN_SPACE),
            (Some(_), true) => Some(DOT),
            (Some(true), false) => Some(" "),
            (Some(false), false) => None,
         };
         if let Some(gap) = gap {
            self.text(gap, None);
         }
         if is_text {
            self.text(part.text, part.color);
         } else {
            self.icons(part.icons);
         }
         follows_text = Some(is_text);
      }
      if follows_text.is_some() {
         self.text(" ", None);
      }
   }
}

#[cfg(test)]
mod tests {
   use super::{
      super::nodes::tests::{
         calls,
         icon,
         node,
         nodes,
      },
      *,
   };
   use crate::gpui::Piece;

   fn text(text: &str) -> DrawnExtra {
      DrawnExtra {
         text: text.into(),
         ..DrawnExtra::default()
      }
   }

   fn drawn(items: &[DrawnExtra]) -> Vec<String> {
      let nodes = nodes();
      let mut row = Row::new(&nodes, node(1), 16.0, 0);
      row.items(items, "-");
      let calls = calls().into_iter();
      let shown = calls.filter(|call| call.starts_with("text") || call.starts_with("svg a"));
      shown.collect()
   }

   #[test]
   fn texts_and_icons_stand_apart() {
      let icons = DrawnExtra {
         icons: vec![icon(None, None)],
         ..text("never shown beside icons")
      };
      assert_eq!(drawn(&[text("a"), text(""), icons.clone(), text("b")]), [
         "text \"-\"",
         "text \"a\"",
         "text \" \"",
         "svg a.svg 16",
         "text \" · \"",
         "text \"b\"",
         "text \" \"",
      ]);
      assert_eq!(drawn(&[icons.clone()])[0], "text \"\\u{2009}\"");
      let without_text = DrawnExtra {
         text: String::new(),
         ..icons
      };
      assert_eq!(drawn(&[without_text])[1], "svg a.svg 16");
      assert!(drawn(&[text("")]).is_empty());
   }

   #[test]
   fn icons_of_two_plugins_sit_next_to_each_other() {
      let icons = DrawnExtra {
         icons: vec![icon(None, None)],
         ..DrawnExtra::default()
      };
      assert_eq!(drawn(&[icons.clone(), icons, text("a")]), [
         "text \"\\u{2009}\"",
         "svg a.svg 16",
         "svg a.svg 16",
         "text \" · \"",
         "text \"a\"",
         "text \" \"",
      ]);
   }

   #[test]
   fn pieces_are_drawn_instead_of_the_whole_text() {
      let piece = |text: &str| {
         Piece {
            text:  text.into(),
            color: None,
            icons: Vec::new(),
         }
      };
      let item = DrawnExtra {
         pieces: vec![piece("one"), piece("two")],
         ..text("one two")
      };
      assert_eq!(drawn(&[item]), [
         "text \"-\"",
         "text \"one\"",
         "text \" · \"",
         "text \"two\"",
         "text \" \"",
      ]);
   }
}
