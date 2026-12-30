use std::{
   collections::BTreeMap,
   vec::IntoIter,
};

use crate::data::{
   self,
   Packed,
   Tree,
};

pub enum Shape {
   One(char),
   Maybe(&'static Self),
   List(&'static Self),
   Named(&'static Self),
   Words(&'static [&'static str]),
   Fields(&'static [(bool, &'static str, &'static Self)]),
}

fn sized(text: &str, out: &mut String) {
   put_digits(text.len() as u64, out);
   out.push(':');
   out.push_str(text);
}

impl Shape {
   fn describe(&self, out: &mut String) {
      match self {
         Self::One(letter) => out.push(*letter),
         Self::Maybe(inner) => {
            out.push('?');
            inner.describe(out);
         },
         Self::List(inner) => {
            out.push('[');
            inner.describe(out);
         },
         Self::Named(inner) => {
            out.push('{');
            inner.describe(out);
         },
         Self::Words(words) => {
            out.push('e');
            put_digits(words.len() as u64, out);
            out.push(';');
            for word in *words {
               sized(word, out);
            }
         },
         Self::Fields(fields) => {
            out.push('o');
            put_digits(fields.len() as u64, out);
            out.push(';');
            for (needed, name, inner) in *fields {
               out.push(if *needed { '!' } else { '~' });
               sized(name, out);
               inner.describe(out);
            }
         },
      }
   }

   #[must_use]
   pub fn text(&self) -> String {
      let mut text = String::new();
      self.describe(&mut text);
      text
   }
}

pub struct Reader {
   bytes: Vec<u8>,
   at:    usize,
   trees: IntoIter<Tree>,
}

impl Reader {
   #[must_use]
   pub fn new(packed: Packed) -> Self {
      Self {
         bytes: packed.bytes,
         at:    0,
         trees: packed.trees.into_iter(),
      }
   }

   fn next(&mut self, count: usize) -> &[u8] {
      let from = self.at;
      self.at = from.saturating_add(count).min(self.bytes.len());
      &self.bytes[from..self.at]
   }

   fn number<const N: usize>(&mut self) -> [u8; N] {
      self.next(N).try_into().unwrap_or([0; N])
   }

   fn count(&mut self) -> usize {
      u32::from_le_bytes(self.number()) as usize
   }

   pub fn given(&mut self) -> bool {
      self.number() == [1]
   }

   pub fn word(&mut self) -> usize {
      usize::from(u16::from_le_bytes(self.number()))
   }

   fn text(&mut self) -> String {
      let length = self.count();
      String::from_utf8_lossy(self.next(length)).into_owned()
   }

   fn many<T>(&mut self, mut read: impl FnMut(&mut Self) -> T) -> impl Iterator<Item = T> {
      let count = self.count();
      (0..count).map(move |_| read(self))
   }

   pub fn or_usual<T: FromJson + Default>(&mut self) -> T {
      if self.given() {
         T::unpack(self)
      } else {
         T::default()
      }
   }
}

pub trait FromJson: Sized {
   const SHAPE: &'static Shape;

   fn unpack(from: &mut Reader) -> Self;

   #[must_use]
   fn from_packed(packed: Option<Packed>) -> Option<Self> {
      packed.map(|packed| Self::unpack(&mut Reader::new(packed)))
   }

   #[must_use]
   fn from_tree(tree: &Tree) -> Option<Self> {
      Self::from_packed(tree.pull(&Self::SHAPE.text()))
   }

   #[must_use]
   fn parse(json: &str) -> Option<Self> {
      Self::from_packed(data::pull(json, &Self::SHAPE.text()))
   }
}

macro_rules! numbers {
   ($($letter:literal $kind:ty as $wire:ty,)*) => {
      $(impl FromJson for $kind {
         const SHAPE: &'static Shape = &Shape::One($letter);

         fn unpack(from: &mut Reader) -> Self {
            <$wire>::from_le_bytes(from.number()) as Self
         }
      })*
   };
}

numbers! {
   'B' u8 as u8,
   'H' u16 as u16,
   'I' u32 as u32,
   'I' usize as u32,
   'Q' u64 as u64,
   'c' i8 as i8,
   'h' i16 as i16,
   'i' i32 as i32,
   'i' isize as i32,
   'q' i64 as i64,
   'f' f64 as f64,
}

impl FromJson for bool {
   const SHAPE: &'static Shape = &Shape::One('b');

   fn unpack(from: &mut Reader) -> Self {
      from.given()
   }
}

impl FromJson for String {
   const SHAPE: &'static Shape = &Shape::One('s');

   fn unpack(from: &mut Reader) -> Self {
      from.text()
   }
}

impl FromJson for Tree {
   const SHAPE: &'static Shape = &Shape::One('j');

   fn unpack(from: &mut Reader) -> Self {
      from.number::<4>();
      from.trees.next().expect("a tree for every place")
   }
}

impl<T: FromJson> FromJson for Option<T> {
   const SHAPE: &'static Shape = &Shape::Maybe(T::SHAPE);

   fn unpack(from: &mut Reader) -> Self {
      from.given().then(|| T::unpack(from))
   }
}

impl<T: FromJson> FromJson for Vec<T> {
   const SHAPE: &'static Shape = &Shape::List(T::SHAPE);

   fn unpack(from: &mut Reader) -> Self {
      from.many(T::unpack).collect()
   }
}

pub trait Name: Ord + Sized {
   fn from_name(name: String) -> Option<Self>;

   fn put_name(&self, out: &mut String);
}

impl Name for String {
   fn from_name(name: String) -> Option<Self> {
      Some(name)
   }

   fn put_name(&self, out: &mut String) {
      self.put_json(out);
   }
}

impl Name for u64 {
   fn from_name(name: String) -> Option<Self> {
      name.parse().ok()
   }

   fn put_name(&self, out: &mut String) {
      out.push('"');
      put_digits(*self, out);
      out.push('"');
   }
}

impl<K: Name, T: FromJson> FromJson for BTreeMap<K, T> {
   const SHAPE: &'static Shape = &Shape::Named(T::SHAPE);

   fn unpack(from: &mut Reader) -> Self {
      let entries = from.many(|from| (from.text(), T::unpack(from)));
      entries
         .filter_map(|(name, value)| Some((K::from_name(name)?, value)))
         .collect()
   }
}

pub trait ToJson {
   fn put_json(&self, out: &mut String);

   fn to_json(&self) -> String {
      let mut json = String::new();
      self.put_json(&mut json);
      json
   }
}

fn put_digits(number: u64, out: &mut String) {
   if number > 9 {
      put_digits(number / 10, out);
   }
   out.push(char::from(b'0' + (number % 10) as u8));
}

fn put_all<T>(
   between: (char, char),
   items: impl IntoIterator<Item = T>,
   out: &mut String,
   mut put: impl FnMut(T, &mut String),
) {
   let mut lead = between.0;
   for item in items {
      out.push(lead);
      put(item, out);
      lead = ',';
   }
   if lead != ',' {
      out.push(lead);
   }
   out.push(between.1);
}

pub struct Object<'a> {
   out:  &'a mut String,
   lead: char,
}

impl<'a> Object<'a> {
   pub const fn open(out: &'a mut String) -> Self {
      Self { out, lead: '{' }
   }

   pub fn put(&mut self, name: &str, value: &(impl ToJson + ?Sized)) {
      self.out.push(self.lead);
      self.lead = ',';
      self.out.push_str(name);
      value.put_json(self.out);
   }

   pub fn close(self) {
      if self.lead == '{' {
         self.out.push('{');
      }
      self.out.push('}');
   }
}

macro_rules! digits {
   ($sign:ident $($kind:ty)*) => {
      $(impl ToJson for $kind {
         fn put_json(&self, out: &mut String) {
            digits!(@$sign self, out);
         }
      })*
   };
   (@plain $number:ident, $out:ident) => {
      put_digits(*$number as u64, $out)
   };
   (@signed $number:ident, $out:ident) => {
      if *$number < 0 {
         $out.push('-');
      }
      put_digits($number.unsigned_abs() as u64, $out)
   };
}

digits!(plain u8 u16 u32 u64 usize);
digits!(signed i8 i16 i32 i64 isize);

impl ToJson for f64 {
   fn put_json(&self, out: &mut String) {
      if self.is_finite() {
         out.push_str(&self.to_string());
      } else {
         out.push_str("null");
      }
   }
}

impl ToJson for bool {
   fn put_json(&self, out: &mut String) {
      let word = if *self { "true" } else { "false" };
      out.push_str(word);
   }
}

fn put_special(letter: u8, out: &mut String) {
   out.push('\\');
   match letter {
      b'"' | b'\\' => out.push(char::from(letter)),
      b'\n' => out.push('n'),
      b'\r' => out.push('r'),
      b'\t' => out.push('t'),
      _ => {
         out.push_str(if letter < 16 { "u000" } else { "u001" });
         out.push(char::from(b"0123456789abcdef"[usize::from(letter % 16)]));
      },
   }
}

impl ToJson for str {
   fn put_json(&self, out: &mut String) {
      out.push('"');
      let mut plain = 0;
      for (at, letter) in self.bytes().enumerate() {
         if letter < b' ' || letter == b'"' || letter == b'\\' {
            out.push_str(&self[plain..at]);
            put_special(letter, out);
            plain = at + 1;
         }
      }
      out.push_str(&self[plain..]);
      out.push('"');
   }
}

impl ToJson for String {
   fn put_json(&self, out: &mut String) {
      self.as_str().put_json(out);
   }
}

impl ToJson for Tree {
   fn put_json(&self, out: &mut String) {
      out.push_str(&self.json(false));
   }
}

impl<T: ToJson + ?Sized> ToJson for &T {
   fn put_json(&self, out: &mut String) {
      (**self).put_json(out);
   }
}

impl<T: ToJson> ToJson for Option<T> {
   fn put_json(&self, out: &mut String) {
      if let Some(value) = self {
         value.put_json(out);
      } else {
         out.push_str("null");
      }
   }
}

impl<T: ToJson> ToJson for [T] {
   fn put_json(&self, out: &mut String) {
      put_all(('[', ']'), self, out, T::put_json);
   }
}

impl<T: ToJson> ToJson for Vec<T> {
   fn put_json(&self, out: &mut String) {
      self.as_slice().put_json(out);
   }
}

impl<K: Name, T: ToJson> ToJson for BTreeMap<K, T> {
   fn put_json(&self, out: &mut String) {
      put_all(('{', '}'), self, out, |(name, value), out| {
         name.put_name(out);
         out.push(':');
         value.put_json(out);
      });
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn a_shape_is_written_down() {
      const PERSON: &Shape = &Shape::Fields(&[
         (true, "id", u64::SHAPE),
         (true, "name", String::SHAPE),
         (false, "bot", bool::SHAPE),
         (true, "avatar", Option::<String>::SHAPE),
      ]);
      assert_eq!(PERSON.text(), "o4;!2:idQ!4:names~3:botb!6:avatar?s");
      assert_eq!(Vec::<BTreeMap<String, i32>>::SHAPE.text(), "[{i");
      assert_eq!(Shape::Words(&["a", "über"]).text(), "e2;1:a5:über");
   }

   #[test]
   fn bytes_become_values() {
      let mut bytes = vec![2, 0, 0, 0, 1, 1, 0, 0, 0, b'x', 0];
      bytes.extend(7u64.to_le_bytes());
      bytes.extend((-2i32).to_le_bytes());
      let mut from = Reader::new(Packed {
         bytes,
         trees: Vec::new(),
      });
      assert_eq!(Vec::<Option<String>>::unpack(&mut from), [
         Some("x".to_owned()),
         None
      ]);
      assert_eq!(u64::unpack(&mut from), 7);
      assert_eq!(isize::unpack(&mut from), -2);
      assert_eq!(u16::unpack(&mut from), 0);
      assert!(!from.or_usual::<bool>());
   }

   #[test]
   fn values_become_json() {
      let map = BTreeMap::from([
         ("a\"b".to_owned(), vec![1.5, f64::NAN]),
         ("c".into(), vec![]),
      ]);
      assert_eq!(map.to_json(), r#"{"a\"b":[1.5,null],"c":[]}"#);
      assert_eq!("ä\n\u{1}\u{1f}\\".to_json(), r#""ä\n\u0001\u001f\\""#);
      assert_eq!((i64::MIN).to_json(), "-9223372036854775808");
      assert_eq!([Some(true), None].as_slice().to_json(), "[true,null]");
      assert_eq!(Vec::<u8>::new().to_json(), "[]");
      assert_eq!(BTreeMap::<String, u8>::new().to_json(), "{}");
      let ids = BTreeMap::from([(80_351_110_224_678_912u64, true)]);
      assert_eq!(ids.to_json(), r#"{"80351110224678912":true}"#);
   }

   #[test]
   fn entries_without_a_number_as_name_are_left_out() {
      let mut bytes = vec![2, 0, 0, 0];
      for (name, value) in [("12", 1), ("me", 0)] {
         bytes.extend((name.len() as u32).to_le_bytes());
         bytes.extend(name.bytes());
         bytes.push(value);
      }
      let mut from = Reader::new(Packed {
         bytes,
         trees: Vec::new(),
      });
      let read = BTreeMap::<u64, bool>::unpack(&mut from);
      assert_eq!(read, BTreeMap::from([(12, true)]));
   }
}
