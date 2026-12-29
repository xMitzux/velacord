use crate::accessories::RenderedAccessory;

const ROOM: f32 = 120.0;
const ICON: f32 = 20.0;
const GAP: f32 = 14.0;
const LETTER: f32 = 8.0;
const CAPITAL: f32 = 10.0;

const fn width(letter: char) -> f32 {
   if letter.is_uppercase() {
      CAPITAL
   } else {
      LETTER
   }
}

fn is_tag(text: &str) -> bool {
   const SHORT: usize = 3;

   text.chars().nth(SHORT).is_none() || !text.chars().any(char::is_lowercase)
}

fn needed(text: &str) -> f32 {
   GAP + text.chars().map(width).sum::<f32>()
}

pub fn fit(items: &mut Vec<RenderedAccessory>) {
   let parts = items.iter().flat_map(RenderedAccessory::parts);
   let fixed = parts.map(|part| {
      let has_tag = !part.text.is_empty() && is_tag(part.text);
      let tag = if has_tag { needed(part.text) } else { 0.0 };
      part.icons.iter().fold(tag, |all, _| all + ICON)
   });
   let mut room = ROOM - fixed.sum::<f32>();
   for item in items.iter_mut() {
      if item.pieces.is_empty() {
         shorten(&mut item.text, &mut room);
         continue;
      }
      item.pieces.retain_mut(|piece| {
         shorten(&mut piece.text, &mut room);
         !piece.text.is_empty() || !piece.icons.is_empty()
      });
   }
   items.retain(|item| !item.is_empty());
}

fn shorten(text: &mut String, room: &mut f32) {
   const LEAST: usize = 3;

   if text.is_empty() || is_tag(text) {
      return;
   }
   let whole = needed(text);
   if whole <= *room {
      *room -= whole;
      return;
   }
   let mut used = GAP + LETTER;
   let kept = text.char_indices().take_while(|&(_, letter)| {
      used += width(letter);
      used <= *room
   });
   let ends = kept.map(|(at, letter)| at + letter.len_utf8());
   let ends = ends.collect::<Vec<_>>();
   match ends.last() {
      Some(&end) if ends.len() >= LEAST => {
         text.truncate(end);
         text.truncate(text.trim_end().len());
         text.push('\u{2026}');
         *room = 0.0;
      },
      _ => text.clear(),
   }
}

#[cfg(test)]
mod tests {
   use super::*;
   use crate::gpui::{
      Icon,
      Piece,
   };

   fn icon() -> Icon {
      Icon {
         frames:     ["a.svg"].into(),
         frame_time: 100,
         color:      None,
         uri:        None,
         radius:     0,
         tip:        None,
      }
   }

   fn item(text: &str) -> RenderedAccessory {
      RenderedAccessory {
         text: text.into(),
         ..RenderedAccessory::default()
      }
   }

   fn fitted<const N: usize>(texts: [&str; N]) -> Vec<String> {
      let mut items = texts.map(item).to_vec();
      fit(&mut items);
      items.into_iter().map(|item| item.text).collect()
   }

   #[test]
   fn a_long_name_leaves_room_for_a_tag() {
      assert_eq!(fitted(["wumpus_"]), ["wumpus_"]);
      assert_eq!(fitted(["wumpus_", "OWNER"]), ["wump\u{2026}", "OWNER"]);
      assert_eq!(fitted(["the_longest_wumpus"]), ["the_longest_\u{2026}"]);
      assert_eq!(fitted(["wumpus_xx", "MOD"]), ["wumpus\u{2026}", "MOD"]);
      assert_eq!(fitted(["wumpus wumpus wumpus", "wumpus"]).len(), 1);
   }

   #[test]
   fn a_text_fits_to_the_last_letter() {
      assert_eq!(fitted(["Wumpuswumpusx"]), ["Wumpuswumpusx"]);
      assert_eq!(fitted(["Wumpuswumpusxx"]), ["Wumpuswumpus\u{2026}"]);
   }

   #[test]
   fn two_letters_alone_are_not_shown() {
      assert_eq!(fitted(["wumpus", "ABCDE12"]), ["ABCDE12"]);
      assert_eq!(fitted(["wumpus", "ABCD12"]), ["wum\u{2026}", "ABCD12"]);
   }

   #[test]
   fn a_tag_is_never_cut() {
      let tags = ["ADMINISTRATOR OF ALL", "mod", "VIP"];
      assert_eq!(fitted(tags), tags);
      assert_eq!(fitted(["wumpus", "ADMINISTRATOR"]), ["ADMINISTRATOR"]);
   }

   #[test]
   fn icons_take_room_and_stay() {
      let mut items = vec![item("wumpus_"), RenderedAccessory {
         icons: vec![icon(), icon(), icon()],
         ..item("")
      }];
      fit(&mut items);
      assert_eq!(items[0].text, "wump\u{2026}");
      assert_eq!(items[1].icons.len(), 3);
   }

   #[test]
   fn a_piece_without_room_disappears() {
      let piece = |text: &str| {
         Piece {
            text:  text.into(),
            color: None,
            icons: Vec::new(),
         }
      };
      let mut items = vec![RenderedAccessory {
         pieces: vec![piece("wumpus and friends"), piece("another"), piece("TAG")],
         ..item("")
      }];
      fit(&mut items);
      let left = items[0].pieces.iter().map(|piece| piece.text.as_str());
      assert_eq!(left.collect::<Vec<_>>(), ["wumpus\u{2026}", "TAG"]);
   }
}
