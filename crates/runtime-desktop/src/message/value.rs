use std::cell::Cell;

use serde::{
   Serialize,
   Serializer,
   ser::Error,
};

use crate::host::{
   Parts,
   WORD,
   glance_at_text,
   nth_word,
   peek,
   words_at,
};

const NULL: usize = 1 << 63;
const BOOL: usize = NULL + 1;
const NUMBER: usize = NULL + 2;
const TEXT: usize = NULL + 3;
const LIST: usize = NULL + 4;

#[repr(C)]
pub struct Root([usize; 16]);

impl Root {
   pub const fn empty() -> Self {
      Self([0; 16])
   }

   pub fn value(&self) -> Option<Value> {
      (self.0[0] <= LIST).then_some(Value(self.0.as_ptr().cast()))
   }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
   name:  usize,
   value: usize,
}

impl Entry {
   const BYTES: usize = WORD + size_of::<Parts>() + Value::BYTES;
   pub const KNOWN: [Self; 6] = [
      Self::at(8, 32),
      Self::at(80, 8),
      Self::at(0, 32),
      Self::at(0, 24),
      Self::at(80, 0),
      Self::at(72, 0),
   ];

   const fn at(name: usize, value: usize) -> Self {
      Self { name, value }
   }
}

#[derive(Clone, Copy)]
pub struct Value(*const u8);

impl Value {
   const BYTES: usize = 0x48;

   const fn inside(self) -> *const u8 {
      self.0.wrapping_add(WORD)
   }

   pub fn starts_with_id(self, entry: &Entry, id: &str) -> bool {
      let first = Parts::peek(self.0.addr()).filter(|entries| entries.len > 0);
      first.is_some_and(|entries| {
         let value = entries.ptr + entry.value;
         let text_is =
            |at, wanted: &str| glance_at_text(at, wanted.len()).is_some_and(|text| text == wanted);
         text_is(entries.ptr + entry.name, "id")
            && peek(value) == Some([TEXT])
            && text_is(value + WORD, id)
      })
   }

   pub unsafe fn json(self, entry: &Entry) -> Option<String> {
      let deep = Cell::new(0);
      let value = Shown {
         value: self,
         entry,
         deep: &deep,
      };
      serde_json::to_string(&value).ok()
   }
}

struct Items {
   start: *const u8,
   len:   usize,
}

impl Items {
   unsafe fn at(place: *const u8) -> Option<Self> {
      let Parts { cap, ptr, len } = unsafe { Parts::at(place) };
      let is_list = cap < NULL && len <= cap && (ptr != 0 || len == 0);
      is_list.then_some(Self {
         start: std::ptr::with_exposed_provenance(ptr),
         len,
      })
   }

   unsafe fn text<'a>(place: *const u8) -> Option<&'a str> {
      let held = unsafe { Self::at(place) }?;
      if held.len == 0 {
         return Some("");
      }
      unsafe { words_at(held.start, held.len) }
   }

   fn each(self, bytes: usize) -> impl Iterator<Item = *const u8> {
      (0..self.len).map(move |at| self.start.wrapping_add(at * bytes))
   }
}

struct Shown<'a> {
   value: Value,
   entry: &'a Entry,
   deep:  &'a Cell<usize>,
}

impl Shown<'_> {
   const fn with(&self, place: *const u8) -> Self {
      Self {
         value: Value(place),
         ..*self
      }
   }

   fn number<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
      let kind = unsafe { self.value.inside().read() };
      let bits = unsafe { nth_word(self.value.inside(), WORD) as u64 };
      match kind {
         0 => to.serialize_u64(bits),
         1 => to.serialize_i64(bits.cast_signed()),
         2 if f64::from_bits(bits).is_finite() => to.serialize_f64(f64::from_bits(bits)),
         _ => Err(S::Error::custom("no number")),
      }
   }

   fn inner<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
      let wrong = || S::Error::custom("no such value");
      let inside = self.value.inside();
      match unsafe { nth_word(self.value.0, 0) } {
         NULL => to.serialize_unit(),
         BOOL => to.serialize_bool(unsafe { inside.read() } != 0),
         NUMBER => self.number(to),
         TEXT => to.serialize_str(unsafe { Items::text(inside) }.ok_or_else(wrong)?),
         LIST => {
            let items = unsafe { Items::at(inside) }.ok_or_else(wrong)?;
            to.collect_seq(items.each(Value::BYTES).map(|item| self.with(item)))
         },
         _ => {
            let entries = unsafe { Items::at(self.value.0) }.ok_or_else(wrong)?;
            to.collect_map(entries.each(Entry::BYTES).map(|entry| {
               let name = Name(entry.wrapping_add(self.entry.name));
               (name, self.with(entry.wrapping_add(self.entry.value)))
            }))
         },
      }
   }
}

impl Serialize for Shown<'_> {
   fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
      const DEEPEST: usize = 64;

      let deep = self.deep.get();
      if deep > DEEPEST {
         return Err(S::Error::custom("too deep"));
      }
      self.deep.set(deep + 1);
      let done = self.inner(to);
      self.deep.set(deep);
      done
   }
}

struct Name(*const u8);

impl Serialize for Name {
   fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
      let name = unsafe { Items::text(self.0) };
      to.serialize_str(name.ok_or_else(|| S::Error::custom("no name"))?)
   }
}

#[cfg(test)]
mod tests {
   use std::mem;

   use serde_json::{
      Value as Json,
      json,
   };

   use super::*;

   type Words = [usize; Value::BYTES / WORD];

   const ENTRY: Entry = Entry::KNOWN[0];

   fn parts<T>(items: Vec<T>) -> [usize; 3] {
      let len = items.len();
      let start = items.leak().as_ptr().expose_provenance();
      [len, start, len]
   }

   fn held(json: &Json) -> Words {
      let mut words: Words = [0; 9];
      match json {
         Json::Null => words[0] = NULL,
         Json::Bool(on) => words[..2].copy_from_slice(&[BOOL, usize::from(*on)]),
         Json::Number(number) => {
            let (kind, bits) = number.as_u64().map_or_else(
               || {
                  number.as_i64().map_or_else(
                     || (2, number.as_f64().unwrap().to_bits()),
                     |negative| (1, negative.cast_unsigned()),
                  )
               },
               |number| (0, number),
            );
            words[..3].copy_from_slice(&[NUMBER, kind, bits as usize]);
         },
         Json::String(text) => {
            words[0] = TEXT;
            words[1..4].copy_from_slice(&parts(text.clone().into_bytes()));
         },
         Json::Array(items) => {
            words[0] = LIST;
            words[1..4].copy_from_slice(&parts(items.iter().map(held).collect()));
         },
         Json::Object(entries) => {
            let entries = entries.iter().map(|(name, value)| {
               let mut entry = [0; Entry::BYTES / WORD];
               entry[1..4].copy_from_slice(&parts(name.clone().into_bytes()));
               entry[4..].copy_from_slice(&held(value));
               entry
            });
            words[..3].copy_from_slice(&parts(entries.collect()));
         },
      }
      words
   }

   fn root(json: &Json) -> Root {
      let mut root = Root::empty();
      root.0[..9].copy_from_slice(&held(json));
      root
   }

   fn read(root: &Root) -> Option<Json> {
      let json = unsafe { root.value()?.json(&ENTRY) }?;
      Some(serde_json::from_str(&json).unwrap())
   }

   #[test]
   fn a_message_reads_back_as_it_was() {
      let message = json!({
         "id": "123",
         "content": "a \"quote\"\n\u{1f600} and \\",
         "empty": "",
         "pinned": false,
         "tts": true,
         "nonce": null,
         "count": 18_446_744_073_709_551_615_u64,
         "below": -5,
         "part": 0.25,
         "embeds": [],
         "mentions": [{ "id": "7", "roles": ["1", "2"] }, {}],
      });
      assert_eq!(read(&root(&message)), Some(message));
   }

   #[test]
   fn the_place_of_names_is_found_by_the_id() {
      let message = root(&json!({ "id": "123" }));
      let value = message.value().unwrap();
      let fits = |id| {
         Entry::KNOWN
            .iter()
            .filter(move |entry| value.starts_with_id(entry, id))
      };
      assert_eq!(fits("123").collect::<Vec<_>>(), [&ENTRY]);
      assert_eq!(fits("124").count(), 0);
      for other in [
         json!({ "id": 123 }),
         json!({ "it": "123" }),
         json!({}),
         json!([]),
         json!(null),
      ] {
         let other = root(&other);
         assert!(!other.value().unwrap().starts_with_id(&ENTRY, "123"));
      }
   }

   #[test]
   fn an_id_of_another_kind_is_no_id() {
      let starts_with_id = |kind| {
         let mut entry = [0; Entry::BYTES / WORD];
         entry[1..4].copy_from_slice(&parts(b"id".to_vec()));
         entry[4..].copy_from_slice(&held(&json!("123")));
         entry[4] = kind;
         let mut message = Root::empty();
         message.0[..3].copy_from_slice(&parts(vec![entry]));
         message.value().unwrap().starts_with_id(&ENTRY, "123")
      };
      assert!(starts_with_id(TEXT));
      assert!(!starts_with_id(LIST));
   }

   #[test]
   fn anything_else_is_no_message() {
      assert!(Root([usize::MAX; 16]).value().is_none());
      let mut odd = root(&json!("text"));
      odd.0[3] = odd.0[1] + 1;
      assert_eq!(read(&odd), None);
      let mut number = root(&json!(1));
      number.0[1] = 3;
      assert_eq!(read(&number), None);
      number.0[1..3].copy_from_slice(&[2, f64::NAN.to_bits() as usize]);
      assert_eq!(read(&number), None);
   }

   #[test]
   fn a_value_in_itself_ends() {
      let nested = |deep| (0..deep).fold(json!([]), |inner, _| json!([inner]));
      assert!(read(&root(&nested(64))).is_some());
      assert_eq!(read(&root(&nested(65))), None);
      assert_eq!(mem::size_of::<Words>(), Value::BYTES);
   }
}
