pub fn protected(word: &str) -> bool {
   word.contains("://")
      || word.starts_with('<')
      || word.starts_with('@')
      || word.starts_with('#')
      || (word.len() > 2 && word.starts_with(':') && word.ends_with(':'))
}

pub fn map_plain(text: &str, mut each: impl FnMut(&str) -> String) -> String {
   let mut out = String::with_capacity(text.len() + 16);
   let mut rest = text;
   while !rest.is_empty() {
      let fence = if rest.starts_with("```") {
         Some("```")
      } else if rest.starts_with('`') {
         Some("`")
      } else {
         None
      };
      if let Some(fence) = fence {
         match rest[fence.len()..].find(fence) {
            Some(end) => {
               let cut = fence.len() * 2 + end;
               out.push_str(&rest[..cut]);
               rest = &rest[cut..];
            },
            None => {
               out.push_str(rest);
               break;
            },
         }
         continue;
      }
      let next = rest.find('`').unwrap_or(rest.len());
      out.push_str(&each(&rest[..next]));
      rest = &rest[next..];
   }
   out
}

fn flush(out: &mut String, word: &mut String, each: &mut impl FnMut(&str) -> String) {
   if word.is_empty() {
      return;
   }
   if protected(word) {
      out.push_str(word);
   } else {
      out.push_str(&each(word));
   }
   word.clear();
}

pub fn map_words(text: &str, mut each: impl FnMut(&str) -> String) -> String {
   map_plain(text, |plain| {
      let mut out = String::with_capacity(plain.len() + 8);
      let mut word = String::new();
      for letter in plain.chars() {
         if letter.is_whitespace() {
            flush(&mut out, &mut word, &mut each);
            out.push(letter);
         } else {
            word.push(letter);
         }
      }
      flush(&mut out, &mut word, &mut each);
      out
   })
}

pub struct Dice(u64);

impl Dice {
   pub const fn new(seed: u64) -> Self {
      Self(seed ^ 0x9E37_79B9_7F4A_7C15)
   }

   pub fn next(&mut self) -> u64 {
      self.0 ^= self.0 << 13;
      self.0 ^= self.0 >> 7;
      self.0 ^= self.0 << 17;
      self.0
   }

   pub fn below(&mut self, limit: u64) -> u64 {
      if limit == 0 { 0 } else { self.next() % limit }
   }

   pub fn chance(&mut self, one_in: u64) -> bool {
      self.below(one_in) == 0
   }
}
