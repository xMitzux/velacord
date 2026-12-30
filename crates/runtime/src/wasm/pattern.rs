use std::ops::Range;

use regress::{
   Flags,
   Match,
   Regex,
};
use wasmtime::component::Resource;

use crate::wasm::{
   Guest,
   bindings::velacord::api::pattern::{
      Hit,
      Host,
      HostMatcher,
      Mode,
      Span,
   },
};

const MOST_TEXT: usize = 16 << 20;

pub struct Matcher {
   regex: Regex,
   most:  usize,
}

impl Matcher {
   fn new(source: &str, wanted: Mode) -> Result<Self, String> {
      let mut flags = Flags::default();
      flags.icase = wanted.contains(Mode::ANY_CASE);
      flags.multiline = wanted.contains(Mode::BY_LINE);
      flags.dot_all = wanted.contains(Mode::DOT_IS_ALL);
      flags.unicode = wanted.contains(Mode::UNICODE);
      let every = wanted.contains(Mode::EVERY);
      Ok(Self {
         regex: Regex::with_flags(source, flags).map_err(|err| err.text)?,
         most:  if every { usize::MAX } else { 1 },
      })
   }

   fn matches<'t>(&'t self, text: &'t str) -> impl Iterator<Item = Match> + 't {
      self.regex.find_iter(text).take(self.most)
   }

   fn replaced(&self, text: &str, template: &str, most: usize) -> Option<String> {
      let mut out = Limited {
         text: String::with_capacity(text.len()),
         most,
      };
      let mut done = 0;
      for found in self.matches(text) {
         out.push(&text[done..found.start()])?;
         fill(&mut out, template, text, &found)?;
         done = found.end();
      }
      out.push(&text[done..])?;
      Some(out.text)
   }
}

struct Limited {
   text: String,
   most: usize,
}

impl Limited {
   fn push(&mut self, piece: &str) -> Option<()> {
      let fits = self.text.len() + piece.len() <= self.most;
      fits.then(|| self.text.push_str(piece))
   }
}

fn fill(out: &mut Limited, template: &str, text: &str, found: &Match) -> Option<()> {
   let mut rest = template;
   while let Some((plain, after)) = rest.split_once('$') {
      let (piece, used) = placeholder(after, text, found).unwrap_or(("$", 0));
      out.push(plain)?;
      out.push(piece)?;
      rest = &after[used..];
   }
   out.push(rest)
}

fn placeholder<'t>(after: &str, text: &'t str, found: &Match) -> Option<(&'t str, usize)> {
   let shown = |range: Option<Range<usize>>| range.map_or("", |range| &text[range]);
   match after.chars().next()? {
      '$' => Some(("$", 1)),
      '&' => Some((&text[found.range()], 1)),
      '`' => Some((&text[..found.start()], 1)),
      '\'' => Some((&text[found.end()..], 1)),
      '<' => {
         found.named_groups().next()?;
         let close = after.find('>')?;
         Some((shown(found.named_group(&after[1..close])), close + 1))
      },
      _ => {
         let digits = after.bytes().take(2).take_while(u8::is_ascii_digit).count();
         let numbered = (1..=digits).rev().find_map(|used| {
            let group = after[..used].parse::<usize>().ok()?;
            (group >= 1 && group <= found.captures.len()).then_some((group, used))
         });
         numbered.map(|(group, used)| (shown(found.group(group)), used))
      },
   }
}

fn span(range: Range<usize>) -> Span {
   let place = |at: usize| u32::try_from(at).unwrap_or(u32::MAX);
   Span {
      start: place(range.start),
      end:   place(range.end),
   }
}

impl Host for Guest {}

impl HostMatcher for Guest {
   fn new(&mut self, pattern: String, mode: Mode) -> Result<Resource<Matcher>, String> {
      let matcher = Matcher::new(&pattern, mode);
      matcher.and_then(|matcher| self.table.push(matcher).map_err(|err| err.to_string()))
   }

   fn swap(&mut self, pattern: Resource<Matcher>, text: String, by: String) -> String {
      let Ok(pattern) = self.table.get(&pattern) else {
         return text;
      };
      pattern.replaced(&text, &by, MOST_TEXT).unwrap_or_else(|| {
         let name = &self.plugin.name;
         log::warn!("[{name}] replacing text went past {MOST_TEXT} bytes, so nothing was replaced");
         text
      })
   }

   fn hits(&mut self, pattern: Resource<Matcher>, text: String) -> Vec<Hit> {
      let matcher = self.table.get(&pattern).into_iter();
      let hits = matcher
         .flat_map(|matcher| matcher.matches(&text))
         .map(|found| {
            let whole = span(found.range());
            let groups = found.captures.into_iter().map(|group| group.map(span));
            let groups = groups.collect();
            Hit { whole, groups }
         });
      hits.collect()
   }

   fn drop(&mut self, pattern: Resource<Matcher>) -> wasmtime::Result<()> {
      self.release(pattern)
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   fn replaced(source: &str, text: &str, template: &str) -> String {
      Matcher::new(source, Mode::EVERY)
         .unwrap()
         .replaced(text, template, 1000)
         .unwrap()
   }

   #[test]
   fn every_placeholder_means_what_it_means_in_javascript() {
      assert_eq!(replaced("b", "abc", "[$&]"), "a[b]c");
      assert_eq!(replaced("b", "abc", "[$`|$']"), "a[a|c]c");
      assert_eq!(replaced("b", "abc", "$$1"), "a$1c");
      assert_eq!(replaced("(a)(b)?", "a-ab", "<$1$2>"), "<a>-<ab>");
      assert_eq!(replaced("(?<name>a)", "a", "$<name>$<none>"), "a");
      assert_eq!(replaced("a", "a", "$<name>"), "$<name>");
   }

   #[test]
   fn numbers_take_two_digits_only_when_there_is_such_a_group() {
      assert_eq!(replaced("(a)", "a", "$12"), "a2");
      assert_eq!(replaced("(a)", "a", "$01$2$0"), "a$2$0");
      let eleven = "(a)(b)(c)(d)(e)(f)(g)(h)(i)(j)(k)";
      assert_eq!(replaced(eleven, "abcdefghijk", "$11$1"), "ka");
   }

   #[test]
   fn a_text_that_grows_too_long_is_refused() {
      let pattern = Matcher::new("a", Mode::EVERY).unwrap();
      assert_eq!(pattern.replaced("aa", "xyz", 6).as_deref(), Some("xyzxyz"));
      assert_eq!(pattern.replaced("aa", "xyz", 5), None);
      assert_eq!(pattern.replaced("aab", "x", 2), None);
   }

   #[test]
   fn without_the_global_flag_only_the_first_one_counts() {
      let pattern = Matcher::new("a", Mode::empty()).unwrap();
      assert_eq!(pattern.replaced("aa", "x", 10).as_deref(), Some("xa"));
   }
}
