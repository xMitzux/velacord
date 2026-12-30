use std::{
   collections::HashSet,
   sync::{
      LazyLock,
      Mutex,
   },
};

use crate::{
   host::WORD,
   switches::locked,
};

const SIZE: usize = 3 * WORD;

#[repr(C, align(8))]
pub struct ShortText([u8; SIZE]);

impl ShortText {
   const INLINE: usize = SIZE - 1;
   const BORROWED: u8 = 0x18;
   const LONGEST: usize = 64;

   pub fn new(text: &str) -> Self {
      Self::cut_at(text, Self::LONGEST)
   }

   pub fn cut_at(text: &str, longest: usize) -> Self {
      if text.len() <= Self::INLINE {
         return Self::inside(text);
      }
      let text = &text[..text.floor_char_boundary(longest)];
      keep(text).map_or_else(|| Self::inside(&dotted(text)), Self::borrowed)
   }

   fn inside(text: &str) -> Self {
      let mut bytes = [0; SIZE];
      let (len, room) = bytes.split_at_mut(1);
      len[0] = u8::try_from(text.len()).unwrap_or(0);
      room[..text.len()].copy_from_slice(text.as_bytes());
      Self(bytes)
   }

   fn borrowed(text: &'static str) -> Self {
      let start = text.as_ptr().expose_provenance();
      let words = [usize::from(Self::BORROWED), start, text.len()];
      let mut bytes = [0; SIZE];
      for (place, word) in bytes.as_chunks_mut().0.iter_mut().zip(words) {
         *place = word.to_ne_bytes();
      }
      Self(bytes)
   }
}

fn dotted(text: &str) -> String {
   let end = text.floor_char_boundary(ShortText::INLINE - '…'.len_utf8());
   format!("{}…", &text[..end])
}

fn keep(text: &str) -> Option<&'static str> {
   static KEPT: LazyLock<Mutex<Kept>> = LazyLock::new(Mutex::default);

   locked(&KEPT).find_or_add(text)
}

#[derive(Default)]
struct Kept(HashSet<&'static str>);

impl Kept {
   const MOST: usize = 2048;

   fn find_or_add(&mut self, text: &str) -> Option<&'static str> {
      if let Some(&known) = self.0.get(text) {
         return Some(known);
      }
      if self.0.len() >= Self::MOST {
         return None;
      }
      let text: &'static str = Box::leak(text.into());
      self.0.insert(text);
      Some(text)
   }
}

#[cfg(test)]
mod tests {
   use super::*;
   use crate::host::words_at;

   fn read(text: &ShortText) -> &str {
      let word = |at: usize| usize::from_ne_bytes(text.0.as_chunks().0[at]);
      match text.0[0] {
         ShortText::BORROWED => {
            assert_eq!(word(0), usize::from(ShortText::BORROWED));
            let start = std::ptr::with_exposed_provenance(word(1));
            unsafe { words_at(start, word(2)) }.unwrap()
         },
         len => str::from_utf8(&text.0[1..=usize::from(len)]).unwrap(),
      }
   }

   #[test]
   fn short_texts_are_held_inside() {
      let longest = "a".repeat(23);
      for text in ["", "wumpus", longest.as_str()] {
         let short = ShortText::new(text);
         assert_eq!(usize::from(short.0[0]), text.len());
         assert_eq!(read(&short), text);
      }
   }

   #[test]
   fn long_texts_are_kept_and_cut_between_letters() {
      let text = "b".repeat(24);
      let first = ShortText::new(&text);
      assert_eq!(first.0[0], ShortText::BORROWED);
      assert_eq!(read(&first), text);
      assert_eq!(first.0, ShortText::new(&text).0);
      assert_eq!(read(&ShortText::new(&"é".repeat(64))), "é".repeat(32));
      assert_eq!(
         read(&ShortText::new(&format!("a{}", "é".repeat(64)))).len(),
         63
      );
      assert_eq!(read(&ShortText::cut_at(&"c".repeat(400), 300)).len(), 300);
   }

   #[test]
   fn only_so_many_texts_are_kept() {
      let mut kept = Kept::default();
      for number in 0..Kept::MOST {
         assert!(kept.find_or_add(&number.to_string()).is_some());
      }
      assert_eq!(kept.find_or_add("one more"), None);
      assert_eq!(kept.find_or_add("7"), Some("7"));
   }

   #[test]
   fn a_text_that_finds_no_room_ends_with_dots() {
      assert_eq!(dotted(&"d".repeat(40)), format!("{}…", "d".repeat(20)));
      let short = ShortText::inside(&dotted(&"é".repeat(40)));
      assert_eq!(read(&short), format!("{}…", "é".repeat(10)));
   }
}
