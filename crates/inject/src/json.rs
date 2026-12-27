#[derive(Clone, Copy)]
pub struct Json<'a>(&'a str);

impl<'a> Json<'a> {
   pub const fn new(text: &'a str) -> Self {
      Self(text)
   }

   pub fn at(self, path: &[&str]) -> Option<Self> {
      path.iter().try_fold(self, |value, name| value.member(name))
   }

   pub fn text(self) -> Option<&'a str> {
      quoted(self.0).map(|(text, _)| text)
   }

   pub fn number(self) -> Option<u32> {
      self.0.parse().ok()
   }

   fn member(self, wanted: &str) -> Option<Self> {
      let mut rest = self.0.trim_start().strip_prefix('{')?;
      loop {
         let (name, after) = quoted(rest.trim_start())?;
         let value = after.trim_start().strip_prefix(':')?.trim_start();
         let (value, after) = value.split_at_checked(length(value)?)?;
         if name == wanted {
            return Some(Self(value));
         }
         rest = after.trim_start().strip_prefix(',')?;
      }
   }
}

fn quoted(text: &str) -> Option<(&str, &str)> {
   let end = length(text.starts_with('"').then_some(text)?)?;
   Some((&text[1..end - 1], &text[end..]))
}

fn length(value: &str) -> Option<usize> {
   let mut open = 0_usize;
   let mut in_text = false;
   let mut bytes = value.bytes().enumerate();
   while let Some((at, byte)) = bytes.next() {
      match byte {
         b'\\' if in_text => {
            bytes.next();
         },
         b'"' => {
            in_text = !in_text;
            if !in_text && open == 0 {
               return Some(at + 1);
            }
         },
         _ if in_text => {},
         b'{' | b'[' => open += 1,
         b'}' | b']' if open == 1 => return Some(at + 1),
         b'}' | b']' if open > 1 => open -= 1,
         b'}' | b']' | b',' | b' ' | b'\t' | b'\r' | b'\n' if open == 0 => {
            return (at > 0).then_some(at);
         },
         _ => {},
      }
   }
   None
}

#[cfg(test)]
mod tests {
   use super::Json;

   const TEXT: &str = r#"
{ "a": 1, "text" : "x, \"y\" } {", "in": { "a": {"b{": [1, {"c": 2}, "]"]}, "deep": {"n": 7 } }, "end":-3.5,"last":true}"#;

   #[test]
   fn finds_a_value_on_its_own_level() {
      let json = Json::new(TEXT);
      assert_eq!(json.at(&["a"]).and_then(Json::number), Some(1));
      assert_eq!(
         json.at(&["text"]).and_then(Json::text),
         Some(r#"x, \"y\" } {"#)
      );
      assert_eq!(
         json.at(&["in", "deep", "n"]).and_then(Json::number),
         Some(7)
      );
      assert_eq!(json.at(&["end"]).map(|value| value.0), Some("-3.5"));
      assert_eq!(json.at(&["last"]).map(|value| value.0), Some("true"));
      for missing in [&["b{"][..], &["deep"], &["in", "text"], &["a", "a"]] {
         assert!(json.at(missing).is_none(), "{missing:?}");
      }
      assert_eq!(json.at(&["text"]).and_then(Json::number), None);
      assert_eq!(json.at(&["a"]).and_then(Json::text), None);
   }

   #[test]
   fn a_cut_or_broken_file_never_panics() {
      for end in 0..TEXT.len() {
         let cut = Json::new(&TEXT[..end]);
         assert!(cut.at(&["last"]).is_none());
         let _ = cut.at(&["in", "deep", "n"]);
      }
      for broken in [
         "",
         "{",
         "{}",
         "[]",
         "{\"a\"",
         "{\"a\":",
         "{\"a\":}",
         "{\"a\" 1}",
         "{\"a\":\"\\",
         "\"",
         "}",
      ] {
         assert!(Json::new(broken).at(&["a"]).is_none(), "{broken}");
         let _ = Json::new(broken).text();
      }
   }
}
