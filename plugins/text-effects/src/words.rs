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
