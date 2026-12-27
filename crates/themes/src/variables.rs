use std::collections::BTreeMap;

const DEEPEST: usize = 16;
const MOST_CALLS: usize = 4096;
const LONGEST: usize = 16 << 10;

pub type Values = BTreeMap<String, String>;

pub fn unquoted(text: &str) -> impl Iterator<Item = (usize, u8)> {
   let mut quote = None;
   let mut escaped = false;
   text.bytes().enumerate().filter(move |(_, byte)| {
      let Some(mark) = quote else {
         quote = matches!(byte, b'"' | b'\'').then_some(*byte);
         return quote.is_none();
      };
      if escaped {
         escaped = false;
      } else if *byte == b'\\' {
         escaped = true;
      } else if *byte == mark {
         quote = None;
      }
      false
   })
}

pub fn outside_brackets(text: &str) -> impl Iterator<Item = (usize, u8)> {
   let mut depth = 0_usize;
   unquoted(text).filter(move |(_, byte)| {
      match byte {
         b'(' => depth += 1,
         b')' => depth = depth.saturating_sub(1),
         _ => return depth == 0,
      }
      false
   })
}

fn closing_bracket(text: &str) -> Option<usize> {
   let mut open = 1_usize;
   let closes = unquoted(text).find(|(_, byte)| {
      match byte {
         b'(' => open += 1,
         b')' => open -= 1,
         _ => {},
      }
      open == 0
   });
   closes.map(|(at, _)| at)
}

struct Call<'t> {
   before:   &'t str,
   name:     String,
   fallback: Option<&'t str>,
   after:    &'t str,
}

fn next_call(text: &str) -> Option<Call<'_>> {
   const VAR: &[u8] = b"var(";
   let at = text
      .as_bytes()
      .windows(VAR.len())
      .position(|word| word.eq_ignore_ascii_case(VAR))?;
   let inside = &text[at + VAR.len()..];
   let end = closing_bracket(inside)?;
   let comma = outside_brackets(&inside[..end])
      .find(|(_, byte)| *byte == b',')
      .map(|(at, _)| at);
   Some(Call {
      before:   &text[..at],
      name:     inside[..comma.unwrap_or(end)].trim().to_ascii_lowercase(),
      fallback: comma.map(|at| inside[at + 1..end].trim()),
      after:    &inside[end + 1..],
   })
}

fn append(text: &mut String, more: &str) {
   text.push_str(&more[..more.floor_char_boundary(LONGEST - text.len())]);
}

struct Resolver<'v> {
   written: &'v Values,
   known:   BTreeMap<&'v str, String>,
   open:    Vec<&'v str>,
   calls:   usize,
}

impl<'v> Resolver<'v> {
   const fn gives_up(&self, depth: usize) -> bool {
      depth >= DEEPEST || self.calls >= MOST_CALLS
   }

   fn value(&mut self, name: &'v str, written: &'v str, depth: usize) -> String {
      if let Some(known) = self.known.get(name) {
         return known.clone();
      }
      if self.gives_up(depth) {
         return written.to_owned();
      }
      self.open.push(name);
      let value = self.fill_in(written, depth + 1);
      self.open.pop();
      self.known.insert(name, value.clone());
      value
   }

   fn fill_in(&mut self, text: &'v str, depth: usize) -> String {
      if self.gives_up(depth) {
         return text.to_owned();
      }
      let mut filled = String::new();
      let mut rest = text;
      while let Some(call) = next_call(rest) {
         append(&mut filled, call.before);
         if filled.len() == LONGEST || self.calls == MOST_CALLS {
            return filled;
         }
         self.calls += 1;
         let written = self.written.get_key_value(&call.name);
         let value = match (written, call.fallback) {
            (Some((name, value)), _) if !self.open.contains(&name.as_str()) => {
               self.value(name, value, depth)
            },
            (_, Some(fallback)) => self.fill_in(fallback, depth + 1),
            _ => String::new(),
         };
         append(&mut filled, &value);
         rest = call.after;
      }
      append(&mut filled, rest);
      filled
   }
}

#[must_use]
pub fn resolve(written: &Values) -> Values {
   let mut resolver = Resolver {
      written,
      known: BTreeMap::new(),
      open: Vec::new(),
      calls: 0,
   };
   written
      .iter()
      .map(|(name, value)| (name.clone(), resolver.value(name, value, 0)))
      .collect()
}

#[cfg(test)]
mod tests {
   use super::*;

   fn resolved<const N: usize>(written: [(&str, &str); N]) -> [String; N] {
      let values = written
         .iter()
         .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
         .collect();
      let resolved = resolve(&values);
      written.map(|(name, _)| resolved[name].clone())
   }

   #[test]
   fn a_variable_takes_the_value_of_another() {
      let values = resolved([
         ("--ink", "#112233"),
         ("--text", "var(--ink)"),
         ("--shadow", "0 0 VAR( --INK , red) / var(--text)"),
         ("--missing", "a var(--nowhere) b"),
         ("--spare", "var(--nowhere, rgb(1, 2, var(--three, 3)))"),
         ("--open", "x var(--ink"),
         ("--quoted", "var(--nowhere, \"a)\\\"b,c\")"),
      ]);
      assert_eq!(values, [
         "#112233",
         "#112233",
         "0 0 #112233 / #112233",
         "a  b",
         "rgb(1, 2, 3)",
         "x var(--ink",
         "\"a)\\\"b,c\"",
      ]);
   }

   #[test]
   fn a_circle_ends_at_the_fallback() {
      assert_eq!(
         resolved([("--a", "var(--b, red)"), ("--b", "var(--a, blue)")]),
         ["blue", "blue"]
      );
      assert_eq!(resolved([("--a", "var(--a)")]), [""]);
   }

   #[test]
   fn a_flood_of_variables_stays_small() {
      let mut values = Values::from([("--v000".to_owned(), "é".repeat(100))]);
      for at in 1..600 {
         let last = format!("var(--v{:03})", at - 1);
         values.insert(format!("--v{at:03}"), last.repeat(9));
      }
      let resolved = resolve(&values);
      assert_eq!(resolved.len(), values.len());
      assert!(resolved.values().all(|value| value.len() <= LONGEST));
      assert_eq!(resolved["--v001"].len(), 1800);
   }

   #[test]
   fn quotes_and_brackets_hide_their_content() {
      let marks = |text: &str| outside_brackets(text).map(|(at, _)| at).collect::<Vec<_>>();
      assert_eq!(marks("a(b)c"), [0, 4]);
      assert_eq!(marks("a\"(\\\"\"b)c"), [0, 6, 8]);
      assert_eq!(marks("'open;"), [0; 0]);
      assert_eq!(closing_bracket("a(b)')')c"), Some(7));
      assert_eq!(closing_bracket("a(b)"), None);
   }
}
