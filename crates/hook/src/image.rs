use std::{
   borrow::Cow,
   fmt,
   path::Path,
   sync::{
      Mutex,
      PoisonError,
   },
};

pub use crate::{
   functions::{
      FunctionStarts,
      FunctionTable,
      Pdata,
      Unwind,
   },
   memory::swap_words,
   patch::{
      sret_callee,
      sret_caller,
   },
};
use crate::search::Remembered;

const LONGEST_ID: usize = 32;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct BuildId {
   bytes: [u8; LONGEST_ID],
   used:  usize,
}

impl BuildId {
   #[must_use]
   pub fn from_bytes(id: &[u8]) -> Option<Self> {
      let mut bytes = [0; LONGEST_ID];
      bytes.get_mut(..id.len())?.copy_from_slice(id);
      (!id.is_empty()).then_some(Self { bytes, used: id.len() })
   }

   #[must_use]
   pub fn from_notes(notes: &[u8]) -> Option<Self> {
      const BUILD_ID: u32 = 3;
      const OWNER: &[u8] = b"GNU\0";

      let mut rest = notes;
      loop {
         let (sizes, after) = rest.split_first_chunk::<12>()?;
         let [owner_size, id_size, kind] =
            [0, 4, 8].map(|at| u32::from_ne_bytes([sizes[at], sizes[at + 1], sizes[at + 2], sizes[at + 3]]));
         let (owner_size, id_size) = (owner_size as usize, id_size as usize);
         let owner = after.get(..owner_size)?;
         let content = after.get(owner_size.next_multiple_of(4)..)?;
         let id = content.get(..id_size)?;
         if kind == BUILD_ID && owner == OWNER {
            return Self::from_bytes(id);
         }
         rest = content.get(id_size.next_multiple_of(4)..)?;
      }
   }

   #[must_use]
   pub fn as_bytes(&self) -> &[u8] {
      &self.bytes[..self.used]
   }
}

impl fmt::Display for BuildId {
   fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
      for byte in self.as_bytes() {
         write!(out, "{byte:02x}")?;
      }
      Ok(())
   }
}

impl fmt::Debug for BuildId {
   fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
      fmt::Display::fmt(self, out)
   }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
   Pe,
   Elf,
   MachO,
}

pub struct Segment<'a> {
   pub addr:       usize,
   pub bytes:      Cow<'a, [u8]>,
   pub executable: bool,
   pub writable:   bool,
}

impl Segment<'_> {
   #[must_use]
   pub fn end(&self) -> usize {
      self.addr + self.bytes.len()
   }

   #[must_use]
   pub fn contains(&self, addr: usize) -> bool {
      self.addr <= addr && addr < self.end()
   }
}

pub struct Image<'a> {
   pub path:              String,
   pub format:            Format,
   pub build_id:          Option<BuildId>,
   pub segments:          Vec<Segment<'a>>,
   pub table:             FunctionTable,
   pub pointer_width:     usize,
   pub(crate) remembered: Remembered,
   pub(crate) references: Mutex<Option<Vec<u64>>>,
}

impl Image<'_> {
   #[must_use]
   pub fn new(path: impl Into<String>, format: Format) -> Self {
      Self {
         path: path.into(),
         format,
         build_id: None,
         segments: Vec::new(),
         table: FunctionTable::Unlisted,
         pointer_width: size_of::<usize>(),
         remembered: Remembered::default(),
         references: Mutex::default(),
      }
   }

   pub fn forget(&self) {
      self.remembered.clear();
      *self.references.lock().unwrap_or_else(PoisonError::into_inner) = None;
   }

   #[must_use]
   pub fn file_name(&self) -> &str {
      let name = Path::new(&self.path).file_name();
      name.and_then(|name| name.to_str()).unwrap_or(&self.path)
   }

   pub(crate) fn code(&self) -> impl Iterator<Item = &Segment<'_>> {
      self.segments.iter().filter(|segment| segment.executable)
   }

   #[must_use]
   pub fn is_code(&self, addr: usize) -> bool {
      self.code().any(|segment| segment.contains(addr))
   }

   pub(crate) fn rest(&self, addr: usize) -> Option<&[u8]> {
      let segment = self.segments.iter().find(|segment| segment.contains(addr))?;
      segment.bytes.get(addr - segment.addr..)
   }

   #[must_use]
   pub fn read(&self, addr: usize, len: usize) -> Option<&[u8]> {
      self.rest(addr)?.get(..len)
   }

   #[must_use]
   pub fn read_u32(&self, addr: usize) -> Option<u32> {
      let bytes = self.read(addr, 4)?.first_chunk()?;
      Some(u32::from_le_bytes(*bytes))
   }

   #[must_use]
   pub fn read_usize(&self, addr: usize) -> Option<usize> {
      let bytes = self.read(addr, self.pointer_width)?;
      Some(bytes.iter().rev().fold(0, |value, byte| value << 8 | usize::from(*byte)))
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   fn note(owner: &[u8], kind: u32, id: &[u8]) -> Vec<u8> {
      let mut note = Vec::new();
      for number in [owner.len() as u32, id.len() as u32, kind] {
         note.extend(number.to_ne_bytes());
      }
      for part in [owner, id] {
         note.extend(part);
         note.resize(note.len().next_multiple_of(4), 0);
      }
      note
   }

   #[test]
   fn the_build_id_is_found_behind_other_notes() {
      let mut notes = note(b"stapsdt\0", 3, &[9; 7]);
      notes.extend(note(b"GNU\0", 1, &[1; 16]));
      notes.extend(note(b"GNU\0", 3, &[0xAB, 1, 2]));
      assert_eq!(BuildId::from_notes(&notes).unwrap().to_string(), "ab0102");
      assert_eq!(BuildId::from_notes(&notes[..notes.len() - 4]), None);
      assert_eq!(BuildId::from_notes(&[]), None);
   }

   #[test]
   fn a_build_id_has_one_to_thirty_two_bytes() {
      assert_eq!(BuildId::from_bytes(&[]), None);
      assert_eq!(BuildId::from_bytes(&[7; 33]), None);
      assert_eq!(BuildId::from_bytes(&[7; 32]).unwrap().as_bytes(), [7; 32]);
   }

   #[test]
   fn reading_stops_at_the_end_of_a_segment() {
      let mut image = Image::new("/opt/discord/Discord", Format::Elf);
      let bytes = Cow::Borrowed(&[1, 2, 3, 4, 5, 6, 7, 8, 9][..]);
      image.segments.push(Segment { addr: 0x100, bytes, executable: false, writable: false });
      assert_eq!(image.file_name(), "Discord");
      assert_eq!(image.read(0x108, 1), Some(&[9][..]));
      assert_eq!(image.read(0x108, 2), None);
      assert_eq!(image.read(0x100, usize::MAX), None);
      assert_eq!(image.read_u32(0x101), Some(0x0504_0302));
      assert_eq!(image.read_usize(0x101), Some(0x0908_0706_0504_0302));
      image.pointer_width = 4;
      assert_eq!(image.read_usize(0x101), Some(0x0504_0302));
      assert!(!image.is_code(0x100));
   }
}
