use std::fmt;

use crate::search::Needle;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pattern(&'static str);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Token {
   Space,
   Any,
   Byte(u8),
}

const fn digit(letter: u8) -> Option<u32> {
   (letter as char).to_digit(16)
}

const fn letter(text: &[u8], at: usize) -> u8 {
   if at < text.len() { text[at] } else { b' ' }
}

#[expect(clippy::cast_possible_truncation, reason = "a byte holds two hex digits")]
const fn token(text: &[u8], at: usize) -> Option<(Token, usize)> {
   let (first, second) = (letter(text, at), letter(text, at + 1));
   match (first, second) {
      (b' ', _) => return Some((Token::Space, 1)),
      (b'?', b' ') => return Some((Token::Any, 1)),
      _ => {},
   }
   if letter(text, at + 2) != b' ' {
      return None;
   }
   match (digit(first), digit(second)) {
      (Some(high), Some(low)) => Some((Token::Byte((high << 4 | low) as u8), 2)),
      _ if first == b'?' && second == b'?' => Some((Token::Any, 2)),
      _ => None,
   }
}

const fn usable(text: &[u8]) -> bool {
   let (mut at, mut has_byte) = (0, false);
   while at < text.len() {
      let Some((token, len)) = token(text, at) else {
         return false;
      };
      has_byte |= matches!(token, Token::Byte(_));
      at += len;
   }
   has_byte
}

impl Pattern {
   #[must_use]
   pub const fn new(text: &'static str) -> Self {
      assert!(usable(text.as_bytes()), "a pattern is made of hex bytes and `?`, with at least one byte");
      Self(text)
   }

   #[must_use]
   pub fn leak(text: String) -> Option<Self> {
      usable(text.as_bytes()).then(|| Self(text.leak()))
   }

   fn bytes(self) -> Vec<Option<u8>> {
      let (text, mut at) = (self.0.as_bytes(), 0);
      let mut bytes = Vec::new();
      while at < text.len()
         && let Some((token, len)) = token(text, at)
      {
         match token {
            Token::Space => {},
            Token::Any => bytes.push(None),
            Token::Byte(byte) => bytes.push(Some(byte)),
         }
         at += len;
      }
      bytes
   }

   #[must_use]
   pub fn find_in(self, code: &[u8]) -> Vec<usize> {
      let wanted = self.bytes();
      let (mut at, mut longest) = (0, 0..0);
      for run in wanted.chunk_by(|left, right| left.is_some() == right.is_some()) {
         let next = at + run.len();
         if run[0].is_some() && run.len() > longest.len() {
            longest = at..next;
         }
         at = next;
      }
      let known: Vec<u8> = wanted[longest.clone()].iter().copied().flatten().collect();
      let Some(needle) = Needle::new(&known) else {
         return Vec::new();
      };
      let fits = |start: &usize| {
         code.get(*start..*start + wanted.len()).is_some_and(|found| {
            wanted.iter().zip(found).all(|(wanted, found)| wanted.is_none_or(|byte| byte == *found))
         })
      };
      needle
         .everywhere(code)
         .filter_map(|hit| hit.checked_sub(longest.start))
         .filter(fits)
         .collect()
   }
}

impl fmt::Display for Pattern {
   fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
      out.write_str(self.0)
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn only_hex_bytes_and_question_marks_make_a_pattern() {
      let texts = [
         "c3", "  CC", "? 90", "90 ??  ? aF ", " ", "??", "? ?? ?", "C", "c3 9", "c390", "x3", "c3 0x90", "c3 ?9", "9? c3", "c3 ????",
      ];
      let usable = texts.map(|text| Pattern::leak(text.to_owned()).is_some());
      assert_eq!(usable.iter().position(|usable| !usable), Some(4));
      assert!(!usable[4..].contains(&true), "{usable:?}");
   }

   #[test]
   fn a_pattern_finds_every_place_it_fits() {
      const CALL: Pattern = Pattern::new("E8 ? ? 00 00 90");
      let code = [0xE8, 1, 2, 0, 0, 0x90, 0xE8, 0xE8, 9, 0, 0, 0x90, 0xE8, 1, 0, 0];
      assert_eq!(CALL.find_in(&code), [0, 6]);
      assert_eq!(Pattern::new("00 00").find_in(&[0; 4]), [0, 1, 2]);
      assert_eq!(Pattern::new("? ? 90").find_in(&[0x90, 0x90, 0x90]), [0]);
      assert_eq!(Pattern::new("90 ?").find_in(&[0x90]), [0; 0]);
      assert_eq!(CALL.to_string(), "E8 ? ? 00 00 90");
   }
}
