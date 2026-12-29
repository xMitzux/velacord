#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
   Comment,
   Keyword,
   Number,
   Plain,
   String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JsonKind {
   Bool,
   Key,
   Null,
   Number,
   Plain,
   Punctuation,
   String,
}

fn paint<K: PartialEq>(source: &str, next: impl Fn(&str, char) -> (K, usize)) -> Vec<(K, &str)> {
   let mut painted: Vec<(K, &str)> = Vec::new();
   let mut from = 0;
   let mut at = 0;
   while let Some(first) = source[at..].chars().next() {
      let (kind, length) = next(&source[at..], first);
      let end = at + length;
      match painted.last_mut() {
         Some((last, text)) if *last == kind => *text = &source[from..end],
         _ => {
            from = at;
            painted.push((kind, &source[from..end]));
         },
      }
      at = end;
   }
   painted
}

fn until(text: &str, stop: impl Fn(char) -> bool) -> usize {
   text.find(stop).unwrap_or(text.len())
}

fn quoted(text: &str, quote: char) -> usize {
   let mut inside = text.char_indices().skip(1);
   while let Some((at, ch)) = inside.next() {
      if ch == '\\' {
         inside.next();
      } else if ch == quote {
         return at + 1;
      } else if ch == '\n' && quote != '`' {
         return at;
      }
   }
   text.len()
}

fn digits(text: &str, radix: u32) -> usize {
   let mut end = 0;
   for (at, ch) in text.char_indices() {
      if ch.is_digit(radix) {
         end = at + 1;
      } else if ch != '_' || at == 0 || at != end {
         break;
      }
   }
   end
}

fn number(text: &str) -> usize {
   let big = |end: usize| end + usize::from(text[end..].starts_with('n'));
   let radix = match text.get(..2) {
      Some("0x" | "0X") => 16,
      Some("0o" | "0O") => 8,
      Some("0b" | "0B") => 2,
      _ => 10,
   };
   if radix != 10 {
      return big(2 + digits(&text[2..], radix));
   }
   let whole = digits(text, 10);
   let share_done = text[whole..].strip_prefix('.');
   let end = share_done.map_or(whole, |share_done| whole + 1 + digits(share_done, 10));
   if let Some(power) = text[end..].strip_prefix(['e', 'E']) {
      let power = power.strip_prefix(['+', '-']).unwrap_or(power);
      let length = digits(power, 10);
      if length > 0 {
         return text.len() - power.len() + length;
      }
   }
   if share_done.is_some() { end } else { big(end) }
}

fn in_word(ch: char) -> bool {
   if ch.is_ascii() {
      ch.is_ascii_alphanumeric() || ch == '_' || ch == '$'
   } else {
      !ch.is_whitespace() && ch != '\u{feff}'
   }
}

fn is_keyword(word: &str) -> bool {
   matches!(
      word,
      "async"
         | "await"
         | "break"
         | "case"
         | "catch"
         | "class"
         | "const"
         | "continue"
         | "default"
         | "delete"
         | "do"
         | "else"
         | "export"
         | "extends"
         | "false"
         | "finally"
         | "for"
         | "from"
         | "function"
         | "if"
         | "import"
         | "in"
         | "instanceof"
         | "let"
         | "new"
         | "null"
         | "of"
         | "return"
         | "static"
         | "super"
         | "switch"
         | "this"
         | "throw"
         | "true"
         | "try"
         | "typeof"
         | "undefined"
         | "var"
         | "void"
         | "while"
         | "yield"
   )
}

#[must_use]
pub fn code(source: &str) -> Vec<(Kind, &str)> {
   paint(source, |text, first| {
      let second = text[first.len_utf8()..].chars().next();
      match (first, second) {
         ('/', Some('/')) => (Kind::Comment, until(text, |ch| ch == '\n')),
         ('/', Some('*')) => {
            let end = text[2..].find("*/");
            (Kind::Comment, end.map_or(text.len(), |end| end + 4))
         },
         ('"' | '\'' | '`', _) => (Kind::String, quoted(text, first)),
         ('0'..='9', _) | ('.', Some('0'..='9')) => (Kind::Number, number(text)),
         _ if in_word(first) => {
            let end = until(text, |ch| !in_word(ch));
            let kind = if is_keyword(&text[..end]) {
               Kind::Keyword
            } else {
               Kind::Plain
            };
            (kind, end)
         },
         _ => (Kind::Plain, first.len_utf8()),
      }
   })
}

#[must_use]
pub fn json(source: &str) -> Vec<(JsonKind, &str)> {
   paint(source, |text, first| {
      let rest = &text[first.len_utf8()..];
      match first {
         '"' => {
            let end = quoted(text, first);
            let after = text[end..].trim_start_matches([' ', '\t', '\r', '\n']);
            let kind = if after.starts_with(':') {
               JsonKind::Key
            } else {
               JsonKind::String
            };
            (kind, end)
         },
         '-' | '0'..='9' if first != '-' || rest.starts_with(|ch: char| ch.is_ascii_digit()) => {
            let in_number = |ch| matches!(ch, '0'..='9' | '.' | 'e' | 'E' | '+' | '-');
            (JsonKind::Number, until(text, |ch| !in_number(ch)))
         },
         '{' | '}' | '[' | ']' | ':' | ',' => (JsonKind::Punctuation, 1),
         'a'..='z' | 'A'..='Z' => {
            let end = until(text, |ch| !ch.is_ascii_alphabetic());
            let kind = match &text[..end] {
               "true" | "false" => JsonKind::Bool,
               "null" => JsonKind::Null,
               _ => JsonKind::Plain,
            };
            (kind, end)
         },
         _ => (JsonKind::Plain, first.len_utf8()),
      }
   })
}

#[must_use]
pub fn looks_like_json(text: &str) -> bool {
   text.trim_start().starts_with(['{', '['])
}

#[cfg(test)]
mod tests {
   use super::*;

   fn shown<K: std::fmt::Debug>(painted: Vec<(K, &str)>) -> String {
      let mut line = String::new();
      for (kind, text) in painted {
         let kind = format!("{kind:?}").to_lowercase();
         line += &format!("{}<{text}>", &kind[..3]);
      }
      line
   }

   #[test]
   fn colors_code() {
      for (source, expected) in [
         ("let ünï = $a;", "key<let>pla< ünï = $a;>"),
         ("// hé\nx", "com<// hé>pla<\nx>"),
         ("a/* c\n */b/*", "pla<a>com</* c\n */>pla<b>com</*>"),
         ("\"x\\\"y\"'é\\é'", "str<\"x\\\"y\"'é\\é'>"),
         ("'a\nb`c\nd`", "str<'a>pla<\nb>str<`c\nd`>"),
         ("\"open \\", "str<\"open \\>"),
         ("newer new", "pla<newer >key<new>"),
         ("a\u{feff}1", "pla<a\u{feff}>num<1>"),
         ("", ""),
      ] {
         assert_eq!(shown(code(source)), expected);
      }
   }

   #[test]
   fn numbers_end_where_they_should() {
      for whole in [
         "1_000", "1e-5", "1.5E+3", ".25", "0xCA_FE", "0b10_01n", "0o7_1", "1_0n", "7.",
      ] {
         assert_eq!(code(whole), [(Kind::Number, whole)]);
      }
      for (source, expected) in [
         ("1e-5+2", "num<1e-5>pla<+>num<2>"),
         ("1..x()", "num<1.>pla<.x()>"),
         ("1__0", "num<1>pla<__0>"),
         ("1.5n", "num<1.5>pla<n>"),
         ("2e+", "num<2>pla<e+>"),
         ("0b12", "num<0b12>"),
      ] {
         assert_eq!(shown(code(source)), expected);
      }
   }

   #[test]
   fn colors_json() {
      for (source, expected) in [
         (
            "{\"id\" \n: \"1\"}",
            "pun<{>key<\"id\">pla< \n>pun<:>pla< >str<\"1\">pun<}>",
         ),
         ("[-4.5e+3,-x]", "pun<[>num<-4.5e+3>pun<,>pla<-x>pun<]>"),
         ("true null nullx é", "boo<true>pla< >nul<null>pla< nullx é>"),
         ("\"open\n\"", "str<\"open>pla<\n>str<\">"),
      ] {
         assert_eq!(shown(json(source)), expected);
      }
      assert!(looks_like_json(" \n[1]") && looks_like_json("{") && !looks_like_json("x{"));
   }
}
