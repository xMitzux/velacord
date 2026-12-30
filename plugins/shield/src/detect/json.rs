#[derive(Clone, Debug, PartialEq)]
pub enum Json {
   Null,
   Bool(bool),
   Number(f64),
   Text(String),
   List(Vec<Json>),
   Object(Vec<(String, Json)>),
}

impl Json {
   pub fn parse(text: &str) -> Option<Self> {
      let mut reader = Reader {
         bytes: text.trim_start_matches('\u{feff}').as_bytes(),
         at:    0,
         depth: 0,
      };
      let value = reader.value()?;
      reader.space();
      (reader.at == reader.bytes.len()).then_some(value)
   }

   pub fn get(&self, key: &str) -> Option<&Self> {
      match self {
         Self::Object(fields) => {
            fields
               .iter()
               .find(|(name, _)| name == key)
               .map(|(_, value)| value)
         },
         _ => None,
      }
   }

   pub fn items(&self) -> &[Self] {
      match self {
         Self::List(items) => items,
         _ => &[],
      }
   }

   pub fn text(&self) -> Option<&str> {
      match self {
         Self::Text(text) => Some(text),
         _ => None,
      }
   }

   pub fn as_plain(&self) -> String {
      match self {
         Self::Text(text) => text.clone(),
         Self::Number(number) => format!("{number}"),
         Self::Bool(flag) => flag.to_string(),
         _ => String::new(),
      }
   }
}

struct Reader<'a> {
   bytes: &'a [u8],
   at:    usize,
   depth: usize,
}

const DEPTH_AT_MOST: usize = 64;

impl Reader<'_> {
   fn space(&mut self) {
      while self
         .bytes
         .get(self.at)
         .is_some_and(|byte| matches!(byte, b' ' | b'\t' | b'\n' | b'\r'))
      {
         self.at += 1;
      }
   }

   fn eat(&mut self, word: &[u8]) -> bool {
      if self.bytes.get(self.at..self.at + word.len()) == Some(word) {
         self.at += word.len();
         true
      } else {
         false
      }
   }

   fn value(&mut self) -> Option<Json> {
      self.space();
      match *self.bytes.get(self.at)? {
         b'{' => self.nested(Self::object),
         b'[' => self.nested(Self::list),
         b'"' => self.string().map(Json::Text),
         b't' => self.eat(b"true").then_some(Json::Bool(true)),
         b'f' => self.eat(b"false").then_some(Json::Bool(false)),
         b'n' => self.eat(b"null").then_some(Json::Null),
         _ => self.number(),
      }
   }

   fn nested(&mut self, read: fn(&mut Self) -> Option<Json>) -> Option<Json> {
      self.depth += 1;
      if self.depth > DEPTH_AT_MOST {
         return None;
      }
      let value = read(self);
      self.depth -= 1;
      value
   }

   fn object(&mut self) -> Option<Json> {
      self.at += 1;
      let mut fields = Vec::new();
      self.space();
      if self.eat(b"}") {
         return Some(Json::Object(fields));
      }
      loop {
         self.space();
         if self.bytes.get(self.at) != Some(&b'"') {
            return None;
         }
         let key = self.string()?;
         self.space();
         if !self.eat(b":") {
            return None;
         }
         let value = self.value()?;
         fields.push((key, value));
         self.space();
         if self.eat(b",") {
            continue;
         }
         return self.eat(b"}").then_some(Json::Object(fields));
      }
   }

   fn list(&mut self) -> Option<Json> {
      self.at += 1;
      let mut items = Vec::new();
      self.space();
      if self.eat(b"]") {
         return Some(Json::List(items));
      }
      loop {
         items.push(self.value()?);
         self.space();
         if self.eat(b",") {
            continue;
         }
         return self.eat(b"]").then_some(Json::List(items));
      }
   }

   fn number(&mut self) -> Option<Json> {
      let start = self.at;
      while self
         .bytes
         .get(self.at)
         .is_some_and(|byte| matches!(byte, b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E'))
      {
         self.at += 1;
      }
      let text = std::str::from_utf8(self.bytes.get(start..self.at)?).ok()?;
      text.parse::<f64>().ok().map(Json::Number)
   }

   fn hex4(&mut self) -> Option<u32> {
      let text = std::str::from_utf8(self.bytes.get(self.at..self.at + 4)?).ok()?;
      self.at += 4;
      u32::from_str_radix(text, 16).ok()
   }

   fn string(&mut self) -> Option<String> {
      self.at += 1;
      let mut out = Vec::new();
      loop {
         let byte = *self.bytes.get(self.at)?;
         self.at += 1;
         match byte {
            b'"' => return String::from_utf8(out).ok(),
            b'\\' => {
               let escaped = *self.bytes.get(self.at)?;
               self.at += 1;
               let plain = match escaped {
                  b'n' => '\n',
                  b't' => '\t',
                  b'r' => '\r',
                  b'b' => '\u{8}',
                  b'f' => '\u{c}',
                  b'u' => {
                     let high = self.hex4()?;
                     let code = if (0xD800..0xDC00).contains(&high) && self.eat(b"\\u") {
                        let low = self.hex4()?;
                        0x10000 + ((high - 0xD800) << 10) + (low.wrapping_sub(0xDC00) & 0x3FF)
                     } else {
                        high
                     };
                     char::from_u32(code).unwrap_or('\u{fffd}')
                  },
                  other => char::from(other),
               };
               let mut buffer = [0; 4];
               out.extend_from_slice(plain.encode_utf8(&mut buffer).as_bytes());
            },
            _ => out.push(byte),
         }
      }
   }
}

pub fn quote(text: &str) -> String {
   let mut out = String::from("\"");
   let mut rest = text;
   while let Some(at) = rest.find(|letter: char| letter < ' ' || matches!(letter, '"' | '\\')) {
      let (plain, special) = rest.split_at(at);
      out += plain;
      out += &match special.as_bytes()[0] {
         byte @ (b'"' | b'\\') => format!("\\{}", char::from(byte)),
         b'\n' => "\\n".to_owned(),
         byte => format!("\\u{byte:04x}"),
      };
      rest = &special[1..];
   }
   out + rest + "\""
}
