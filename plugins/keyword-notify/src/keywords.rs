use velacord_sdk::pattern::{
   self,
   Mode,
};

const COMMENT: char = '#';
const FENCE: char = '/';

enum Matcher {
   Text(Vec<char>),
   Regex(pattern::Matcher),
}

pub struct Keyword {
   pub line: String,
   matcher:  Matcher,
}

pub struct Keywords {
   pub list:   Vec<Keyword>,
   pub broken: Vec<String>,
}

fn is_word_letter(letter: char) -> bool {
   letter.is_alphanumeric() || letter == '_'
}

fn lowered(text: &str) -> Vec<char> {
   text.chars().flat_map(char::to_lowercase).collect()
}

fn length_at_start(text: &str, wanted: &[char]) -> Option<usize> {
   let mut left = wanted;
   for (at, letter) in text.char_indices() {
      if left.is_empty() {
         return Some(at);
      }
      for lower in letter.to_lowercase() {
         let (first, others) = left.split_first()?;
         if *first != lower {
            return None;
         }
         left = others;
      }
   }
   left.is_empty().then_some(text.len())
}

fn stands_alone(text: &str, start: usize, end: usize) -> bool {
   let found = &text[start..end];
   let joins = |inside: Option<char>, outside: Option<char>| {
      inside.is_some_and(is_word_letter) && outside.is_some_and(is_word_letter)
   };
   !joins(found.chars().next(), text[..start].chars().next_back())
      && !joins(found.chars().next_back(), text[end..].chars().next())
}

fn find_text(text: &str, wanted: &[char], whole_words: bool) -> Option<String> {
   text.char_indices().find_map(|(start, _)| {
      let end = start + length_at_start(&text[start..], wanted)?;
      (!whole_words || stands_alone(text, start, end)).then(|| text[start..end].to_owned())
   })
}

const FLAGS: [(char, Mode); 5] = [
   ('g', Mode::EVERY),
   ('i', Mode::ANY_CASE),
   ('m', Mode::BY_LINE),
   ('s', Mode::DOT_IS_ALL),
   ('u', Mode::UNICODE),
];

fn flags_in(letters: &str) -> Result<Mode, String> {
   let mut chosen = Mode::empty();
   for letter in letters.chars() {
      let known = FLAGS.iter().find(|(flag, _)| *flag == letter);
      chosen |= known.ok_or_else(|| format!("unknown flag {letter}"))?.1;
   }
   Ok(chosen)
}

fn regex_parts(line: &str) -> Option<(&str, &str)> {
   let (source, flags) = line.strip_prefix(FENCE)?.rsplit_once(FENCE)?;
   let is_regex = !source.is_empty() && flags.chars().all(|letter| letter.is_ascii_alphabetic());
   is_regex.then_some((source, flags))
}

fn matcher_of(line: &str) -> Result<Matcher, String> {
   match regex_parts(line) {
      Some((source, flags)) => pattern::Matcher::new(source, flags_in(flags)?).map(Matcher::Regex),
      None => Ok(Matcher::Text(lowered(line))),
   }
}

impl Keyword {
   pub fn find(&self, text: &str, whole_words: bool) -> Option<String> {
      match &self.matcher {
         Matcher::Text(wanted) => find_text(text, wanted, whole_words),
         Matcher::Regex(pattern) => {
            pattern
               .hits(text)
               .into_iter()
               .filter_map(|found| {
                  let start = usize::try_from(found.whole.start).ok()?;
                  let end = usize::try_from(found.whole.end).ok()?;
                  text.get(start..end)
               })
               .find(|found| !found.is_empty())
               .map(str::to_owned)
         },
      }
   }
}

impl Keywords {
   pub fn read(text: &str) -> Self {
      let mut keywords = Self {
         list:   Vec::new(),
         broken: Vec::new(),
      };
      let lines = text
         .lines()
         .map(str::trim)
         .filter(|line| !line.is_empty() && !line.starts_with(COMMENT));
      for line in lines {
         match matcher_of(line) {
            Ok(matcher) => {
               keywords.list.push(Keyword {
                  line: line.to_owned(),
                  matcher,
               });
            },
            Err(reason) => keywords.broken.push(format!("{line} ({reason})")),
         }
      }
      keywords
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   fn found(text: &str, keyword: &str, whole_words: bool) -> Option<String> {
      find_text(text, &lowered(keyword), whole_words)
   }

   #[test]
   fn ignores_big_and_small_letters() {
      assert_eq!(found("Hello ANNA!", "anna", true).as_deref(), Some("ANNA"));
      assert_eq!(found("GRÜßE", "grüße", true).as_deref(), Some("GRÜßE"));
   }

   #[test]
   fn whole_words_work_in_every_language() {
      assert_eq!(found("category", "cat", true), None);
      assert_eq!(found("category", "cat", false).as_deref(), Some("cat"));
      assert_eq!(found("überall", "all", true), None);
      assert_eq!(found("это кот.", "кот", true).as_deref(), Some("кот"));
      assert_eq!(found("которые, кот", "кот", true).as_deref(), Some("кот"));
      assert_eq!(found("I like c++11", "c++", true).as_deref(), Some("c++"));
   }

   #[test]
   fn tells_regexes_from_words() {
      assert_eq!(regex_parts("/ca+t/i"), Some(("ca+t", "i")));
      assert_eq!(regex_parts("/a\\/b/"), Some(("a\\/b", "")));
      assert_eq!(regex_parts("/help"), None);
      assert_eq!(regex_parts("and/or"), None);
      assert_eq!(regex_parts("//"), None);
   }
}
