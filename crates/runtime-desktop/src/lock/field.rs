const MOST: usize = 256;

#[derive(Default)]
pub struct Field {
   typed: Vec<u16>,
   whole: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wish {
   Nothing,
   Redraw,
   Paste,
   Submit,
}

impl Field {
   pub fn key(&mut self, unit: u16) -> Wish {
      match unit {
         0x01 => {
            self.whole = !self.typed.is_empty();
            Wish::Redraw
         },
         0x08 if !self.whole => {
            let gone = self.typed.pop();
            let paired = gone.is_some_and(|gone| (0xDC00..0xE000).contains(&gone));
            if paired {
               self.typed.pop();
            }
            Wish::Redraw
         },
         0x08 | 0x1B | 0x7F => {
            self.clear();
            Wish::Redraw
         },
         0x0D => Wish::Submit,
         0x16 => Wish::Paste,
         0x20.. => {
            self.add(&[unit]);
            Wish::Redraw
         },
         _ => Wish::Nothing,
      }
   }

   pub fn paste(&mut self, text: &str) {
      let line = text.lines().next().unwrap_or_default();
      self.add(&line.encode_utf16().collect::<Vec<_>>());
   }

   fn add(&mut self, units: &[u16]) {
      if self.whole {
         self.clear();
      }
      if self.typed.len() + units.len() <= MOST {
         self.typed.extend_from_slice(units);
      }
   }

   pub fn clear(&mut self) {
      self.typed.fill(0);
      self.typed.clear();
      self.whole = false;
   }

   pub fn take(&mut self) -> Option<String> {
      let text = String::from_utf16(&self.typed).ok();
      self.clear();
      text.filter(|text| !text.is_empty())
   }

   pub fn count(&self) -> usize {
      let second = |unit: &&u16| !(0xDC00..0xE000).contains(*unit);
      self.typed.iter().filter(second).count()
   }

   pub const fn is_whole(&self) -> bool {
      self.whole
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   fn typed(field: &mut Field, text: &str) {
      for unit in text.encode_utf16() {
         field.key(unit);
      }
   }

   #[test]
   fn letters_go_in_and_come_out_once() {
      let mut field = Field::default();
      typed(&mut field, "gehört €");
      assert_eq!(field.count(), 8);
      assert_eq!(field.key(0x0D), Wish::Submit);
      assert_eq!(field.take().as_deref(), Some("gehört €"));
      assert_eq!(field.take(), None);
   }

   #[test]
   fn a_letter_of_two_halves_leaves_as_one() {
      let mut field = Field::default();
      typed(&mut field, "a🔒");
      assert_eq!(field.count(), 2);
      field.key(0x08);
      assert_eq!(field.count(), 1);
      field.key(0x08);
      field.key(0x08);
      assert_eq!(field.take(), None);
   }

   #[test]
   fn all_of_it_can_be_replaced_or_removed() {
      let mut field = Field::default();
      field.key(0x01);
      assert!(!field.is_whole());
      typed(&mut field, "1234");
      field.key(0x01);
      assert!(field.is_whole());
      typed(&mut field, "9");
      assert_eq!(field.take().as_deref(), Some("9"));
      for unit in [0x08, 0x1B, 0x7F] {
         typed(&mut field, "1234");
         field.key(0x01);
         field.key(unit);
         assert_eq!(field.count(), 0, "{unit:#x}");
      }
   }

   #[test]
   fn only_one_line_is_pasted_and_nothing_gets_too_long() {
      let mut field = Field::default();
      assert_eq!(field.key(0x16), Wish::Paste);
      field.paste("open sesame\r\nmore");
      assert_eq!(field.take().as_deref(), Some("open sesame"));
      field.paste(&"x".repeat(MOST + 1));
      assert_eq!(field.count(), 0);
      field.paste(&"x".repeat(MOST));
      typed(&mut field, "y");
      assert_eq!(field.count(), MOST);
   }
}
