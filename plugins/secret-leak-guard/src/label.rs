pub struct Labelled<'a> {
   pub value: &'a str,
   pub alone: bool,
}

fn is_markup(letter: char) -> bool {
   matches!(letter, '*' | '`' | '|' | '"' | '\'' | '~' | '„' | '“' | '”')
}

pub fn clean(value: &str) -> &str {
   value
      .trim_matches(is_markup)
      .trim_end_matches([',', ';', ')', ']', '}'])
      .trim_matches(is_markup)
}

pub fn after_sign<'a>(rest: &'a str, signs: &[char]) -> Option<&'a str> {
   let rest =
      rest.trim_start_matches(|letter: char| matches!(letter, ' ' | '\t') || is_markup(letter));
   let arrow = rest.strip_prefix("->").or_else(|| rest.strip_prefix("=>"));
   arrow.or_else(|| {
      rest
         .strip_prefix(signs)
         .map(|rest| rest.trim_start_matches(['=', ':', '>']))
   })
}

pub fn first_value(rest: &str) -> Labelled<'_> {
   let rest = rest.trim_start_matches(|letter: char| letter.is_whitespace() || is_markup(letter));
   let line = rest.lines().next().unwrap_or_default();
   let mut pieces = line.split_whitespace();
   let value = clean(pieces.next().unwrap_or_default());
   Labelled {
      value,
      alone: pieces.next().is_none(),
   }
}

pub fn places<'a>(text: &'a str, labels: &[&str], inside_words: bool) -> Vec<&'a str> {
   let mut found = Vec::new();
   for label in labels {
      for (at, _) in text.match_indices(label) {
         let before = text[..at].chars().next_back();
         if inside_words || !before.is_some_and(char::is_alphanumeric) {
            found.push(&text[at + label.len()..]);
         }
      }
   }
   found
}

pub fn values<'a>(
   text: &'a str,
   labels: &[&str],
   signs: &[char],
   inside_words: bool,
) -> Vec<Labelled<'a>> {
   places(text, labels, inside_words)
      .into_iter()
      .filter_map(|rest| after_sign(rest, signs))
      .map(first_value)
      .collect()
}

pub fn is_hidden(value: &str) -> bool {
   value
      .chars()
      .all(|letter| matches!(letter, '*' | '.' | '…' | '•' | 'x' | '?' | '-' | '_' | '#'))
}
