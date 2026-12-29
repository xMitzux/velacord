use regress::Regex;

pub struct Pattern(Option<Regex>);

impl Pattern {
   pub fn new(source: &str) -> Self {
      Self::with_flags(source, "")
   }

   pub fn caseless(source: &str) -> Self {
      Self::with_flags(source, "i")
   }

   pub fn with_flags(source: &str, flags: &str) -> Self {
      Self(Regex::with_flags(source, flags).ok())
   }

   pub fn valid(&self) -> bool {
      self.0.is_some()
   }

   pub fn test(&self, text: &str) -> bool {
      self
         .0
         .as_ref()
         .is_some_and(|regex| regex.find(text).is_some())
   }

   pub fn first<'text>(&self, text: &'text str, group: usize) -> Option<&'text str> {
      let found = self.0.as_ref()?.find(text)?;
      found.group(group).and_then(|range| text.get(range))
   }

   pub fn all<'text>(&self, text: &'text str, group: usize) -> Vec<&'text str> {
      let Some(regex) = &self.0 else {
         return Vec::new();
      };
      regex
         .find_iter(text)
         .filter_map(|found| found.group(group).and_then(|range| text.get(range)))
         .collect()
   }

   pub fn replace_all(&self, text: &str, with: &str) -> String {
      let Some(regex) = &self.0 else {
         return text.to_owned();
      };
      let mut out = String::with_capacity(text.len());
      let mut copied = 0;
      for found in regex.find_iter(text) {
         let range = found.range();
         if range.start < copied {
            continue;
         }
         out.push_str(text.get(copied..range.start).unwrap_or_default());
         out.push_str(with);
         copied = range.end;
      }
      out.push_str(text.get(copied..).unwrap_or_default());
      out
   }
}

pub fn any(patterns: &[Pattern], text: &str) -> bool {
   patterns.iter().any(|pattern| pattern.test(text))
}
