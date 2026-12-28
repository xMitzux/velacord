#[derive(
   Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub struct Element {
   pub make:   usize,
   pub finish: usize,
   pub bytes:  usize,
}

impl Element {
   pub const fn calls(&mut self) -> [&mut usize; 2] {
      [&mut self.make, &mut self.finish]
   }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Choice {
   pub make:  usize,
   pub bytes: usize,
}

#[derive(
   Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub struct Boxed {
   pub at:    usize,
   pub bytes: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct List {
   pub ptr: usize,
   pub len: usize,
}

#[derive(
   Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub struct Tag<T> {
   pub at:    usize,
   pub value: T,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ElementId {
   pub kind: Tag<u8>,
   pub key:  usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct NamedId {
   pub id:   ElementId,
   pub name: usize,
}
