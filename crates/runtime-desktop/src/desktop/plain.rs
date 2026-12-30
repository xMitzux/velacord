const MARKS: [&str; 4] = ["**", "__", "~~", "`"];

pub fn plain(text: &str) -> String {
   let mut bare = text.to_owned();
   for mark in MARKS {
      bare = bare.replace(mark, "");
   }
   let lines: Vec<String> = bare.lines().map(upright).collect();
   lines.join("\n")
}

fn upright(line: &str) -> String {
   let mut kept = String::with_capacity(line.len());
   let mut opened = None;
   let mut before: Option<char> = None;
   let mut rest = line.chars().peekable();
   while let Some(ch) = rest.next() {
      let after = rest.peek().copied();
      let starts_word = after.is_some_and(|ch| !ch.is_whitespace())
         && before.is_none_or(|ch| !ch.is_alphanumeric());
      let ends_word = before.is_some_and(|ch| !ch.is_whitespace())
         && after.is_none_or(|ch| !ch.is_alphanumeric());
      before = Some(ch);
      match (ch, opened) {
         ('*', Some(at)) if ends_word => {
            kept.remove(at);
            opened = None;
            continue;
         },
         ('*', None) if starts_word => opened = Some(kept.len()),
         _ => {},
      }
      kept.push(ch);
   }
   kept
}

#[cfg(test)]
mod tests {
   use super::plain;

   #[test]
   fn only_the_words_stay() {
      for (marked, words) in [
         (
            "__New__: **three ~~old~~ `cargo` ways**",
            "New: three old cargo ways",
         ),
         (
            "one *short* and *a longer* piece",
            "one short and a longer piece",
         ),
         ("[*Caf\u{e9}*], done", "[Caf\u{e9}], done"),
         ("*first*\nsecond *line*", "first\nsecond line"),
      ] {
         assert_eq!(plain(marked), words);
      }
   }

   #[test]
   fn stars_without_a_partner_stay() {
      for text in [
         "2 * 3 * 4",
         "5*6*7",
         "a*b* c",
         "*open",
         "close*",
         "* point",
         "*",
         "",
      ] {
         assert_eq!(plain(text), text);
      }
      assert_eq!(plain("*a\nb*"), "*a\nb*");
   }

   #[test]
   fn every_line_is_read_on_its_own() {
      assert_eq!(plain("*one*\n* two\n*three*"), "one\n* two\nthree");
   }
}
