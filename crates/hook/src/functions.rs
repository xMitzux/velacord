use std::sync::OnceLock;

use crate::image::Image;

type Span = (usize, usize);

#[derive(Default)]
pub enum FunctionTable {
   #[default]
   Unlisted,
   Starts(FunctionStarts),
   Pdata(Pdata),
   Unwind(Unwind),
}

pub struct FunctionStarts {
   list:  Span,
   first: usize,
   known: OnceLock<Vec<usize>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pdata {
   base:   usize,
   list:   Span,
   packed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unwind {
   header: usize,
}

fn number(bytes: &mut &[u8]) -> Option<usize> {
   let mut value = 0;
   for shift in (0..).step_by(7) {
      let byte = *bytes.split_off_first()?;
      value |= usize::from(byte & 0x7F).checked_shl(shift)?;
      if byte < 0x80 {
         break;
      }
   }
   Some(value)
}

fn offset(bytes: &mut &[u8]) -> Option<isize> {
   let (value, rest) = bytes.split_first_chunk()?;
   *bytes = rest;
   Some(i32::from_le_bytes(*value) as isize)
}

fn encoded(bytes: &mut &[u8], encoding: u8, pointer: usize) -> Option<isize> {
   const SIGNED: u8 = 8;
   let size = match encoding & 7 {
      0 => pointer,
      2 => 2,
      3 => 4,
      4 => 8,
      _ => return None,
   };
   let value = bytes.split_off(..size)?.iter().rev().fold(0, |value, byte| value << 8 | isize::from(*byte));
   let spare = isize::BITS as usize - size * 8;
   Some(if encoding & SIGNED == 0 { value } else { value << spare >> spare })
}

impl FunctionStarts {
   #[must_use]
   pub const fn new(addr: usize, len: usize, first: usize) -> Self {
      Self { list: (addr, len), first, known: OnceLock::new() }
   }

   fn all(&self, image: &Image<'_>) -> &[usize] {
      self.known.get_or_init(|| {
         let mut steps = image.read(self.list.0, self.list.1).unwrap_or_default();
         let mut at = self.first;
         let mut starts = Vec::new();
         while let Some(step) = number(&mut steps).filter(|step| *step > 0) {
            at = at.wrapping_add(step);
            starts.push(at);
         }
         starts
      })
   }
}

impl Pdata {
   const AMD64: u16 = 0x8664;
   const ARM64: u16 = 0xAA64;

   #[must_use]
   pub const fn new(machine: u16, base: usize, addr: usize, len: usize) -> Option<Self> {
      let packed = match machine {
         Self::AMD64 => false,
         Self::ARM64 => true,
         _ => return None,
      };
      let table = Self { base, list: (addr, len), packed };
      if addr == base || table.count() == 0 { None } else { Some(table) }
   }

   #[must_use]
   pub fn bytes<'i>(&self, image: &'i Image<'_>) -> Option<&'i [u8]> {
      image.read(self.list.0, self.list.1)
   }

   const fn row(&self) -> usize {
      if self.packed { 8 } else { 12 }
   }

   const fn count(&self) -> usize {
      self.list.1 / self.row()
   }

   fn field(&self, image: &Image<'_>, index: usize, at: usize) -> Option<usize> {
      image.read_u32(self.list.0 + index * self.row() + at).map(|field| field as usize)
   }

   fn len(&self, image: &Image<'_>, index: usize) -> Option<usize> {
      let unwind = self.field(image, index, 4)?;
      if !self.packed {
         return unwind.checked_sub(self.field(image, index, 0)?);
      }
      let words = match unwind & 3 {
         0 => image.read_u32(self.base + unwind)? as usize & 0x3_FFFF,
         1 | 2 => unwind >> 2 & 0x7FF,
         _ => return None,
      };
      Some(words * 4)
   }
}

impl Unwind {
   const ROWS: usize = 12;
   const ROW: usize = 8;

   #[must_use]
   pub const fn new(header: usize) -> Self {
      Self { header }
   }

   fn count(&self, image: &Image<'_>) -> usize {
      const VERSION: u8 = 1;
      const COUNT_AS_U32: u8 = 0x03;
      const ROWS_FROM_HEADER_AS_I32: u8 = 0x3B;
      match image.read(self.header, Self::ROWS) {
         Some(&[VERSION, frames, COUNT_AS_U32, ROWS_FROM_HEADER_AS_I32, _, _, _, _, a, b, c, d])
            if frames & 7 == 3 =>
         {
            u32::from_le_bytes([a, b, c, d]) as usize
         },
         _ => 0,
      }
   }

   fn row(&self, image: &Image<'_>, index: usize) -> Option<(usize, usize)> {
      let mut row = image.read(self.header + Self::ROWS + index * Self::ROW, Self::ROW)?;
      let mut place = || self.header.checked_add_signed(offset(&mut row)?);
      Some((place()?, place()?))
   }

   fn len(&self, image: &Image<'_>, index: usize) -> Option<usize> {
      const RELATIVE: u8 = 0x10;
      const HOW: u8 = 0x70;

      let (start, entry) = self.row(image, index)?;
      let common = (entry + 4).checked_sub(image.read_u32(entry + 4)? as usize)?;
      let encoding = Self::encoding(image, common)?;
      let mut fields = image.rest(entry + 8)?;
      let first = encoded(&mut fields, encoding, image.pointer_width)?;
      let from = match encoding & HOW {
         0 => 0,
         RELATIVE => entry + 8,
         _ => return None,
      };
      let len = encoded(&mut fields, encoding, image.pointer_width)?;
      (from.checked_add_signed(first)? == start).then_some(len)?.try_into().ok()
   }

   fn encoding(image: &Image<'_>, common: usize) -> Option<u8> {
      const LONG_FORM: u32 = 0xFFFF_FFF0;
      const LONGEST_NAMES: usize = 16;

      if image.read_u32(common)? >= LONG_FORM || image.read_u32(common + 4)? != 0 {
         return None;
      }
      let mut fields = image.rest(common + 8)?;
      let version = *fields.split_off_first()?;
      let end = fields.iter().take(LONGEST_NAMES).position(|letter| *letter == 0)?;
      let names = fields.split_off(..end)?;
      fields.split_off_first()?;
      number(&mut fields)?;
      number(&mut fields)?;
      if version == 1 {
         fields.split_off_first()?;
      } else {
         number(&mut fields)?;
      }
      let Some((b'z', names)) = names.split_first() else {
         return Some(0);
      };
      number(&mut fields)?;
      let mut encoding = 0;
      for name in names {
         match name {
            b'S' => {},
            b'L' => _ = fields.split_off_first()?,
            b'R' => encoding = *fields.split_off_first()?,
            b'P' => {
               let personality = *fields.split_off_first()?;
               encoded(&mut fields, personality, image.pointer_width)?;
            },
            _ => return None,
         }
      }
      Some(encoding)
   }
}

impl FunctionTable {
   fn count(&self, image: &Image<'_>) -> usize {
      match self {
         Self::Unlisted => 0,
         Self::Starts(starts) => starts.all(image).len(),
         Self::Pdata(pdata) => pdata.count(),
         Self::Unwind(unwind) => unwind.count(image),
      }
   }

   fn start(&self, image: &Image<'_>, index: usize) -> Option<usize> {
      match self {
         Self::Unlisted => None,
         Self::Starts(starts) => starts.all(image).get(index).copied(),
         Self::Pdata(pdata) => Some(pdata.base + pdata.field(image, index, 0)?),
         Self::Unwind(unwind) => Some(unwind.row(image, index)?.0),
      }
   }

   fn span(&self, image: &Image<'_>, index: usize) -> Option<Span> {
      let start = self.start(image, index)?;
      let end = match self {
         Self::Unlisted => return None,
         Self::Starts(starts) => {
            let section = image.code().find(|segment| segment.contains(start))?.end();
            starts.all(image).get(index + 1).map_or(section, |next| section.min(*next))
         },
         Self::Pdata(pdata) => start.checked_add(pdata.len(image, index)?)?,
         Self::Unwind(unwind) => start.checked_add(unwind.len(image, index)?)?,
      };
      Some((start, end))
   }

   fn last_up_to(&self, image: &Image<'_>, addr: usize) -> Option<usize> {
      let (mut below, mut above) = (0, self.count(image));
      while below < above {
         let middle = below.midpoint(above);
         if self.start(image, middle)? > addr {
            above = middle;
         } else {
            below = middle + 1;
         }
      }
      below.checked_sub(1)
   }
}

impl Image<'_> {
   #[must_use]
   pub const fn base(&self) -> usize {
      match &self.table {
         FunctionTable::Pdata(pdata) => pdata.base,
         _ => 0,
      }
   }

   #[must_use]
   pub const fn has_pdata(&self) -> bool {
      matches!(self.table, FunctionTable::Pdata(_))
   }

   #[must_use]
   pub const fn has_function_starts(&self) -> bool {
      matches!(self.table, FunctionTable::Starts(_))
   }

   #[must_use]
   pub fn functions(&self) -> Vec<Span> {
      let every = 0..self.table.count(self);
      let mut functions: Vec<Span> = every.filter_map(|index| self.table.span(self, index)).collect();
      functions.sort_unstable();
      functions
   }

   #[must_use]
   pub fn function_bounds(&self, addr: usize) -> Option<Span> {
      let index = self.table.last_up_to(self, addr)?;
      self.table.span(self, index).filter(|(_, end)| addr < *end)
   }

   #[must_use]
   pub fn function_containing(&self, addr: usize) -> Option<usize> {
      if self.has_pdata() {
         return Some(self.function_bounds(addr)?.0);
      }
      self.table.start(self, self.table.last_up_to(self, addr)?)
   }

   #[must_use]
   pub fn is_function(&self, addr: usize) -> bool {
      let could_be_missing = match &self.table {
         FunctionTable::Unlisted => true,
         FunctionTable::Unwind(_) => self.function_bounds(addr).is_none() && self.lists_around(addr),
         _ => false,
      };
      if could_be_missing { self.is_code(addr) } else { self.function_containing(addr) == Some(addr) }
   }

   fn lists_around(&self, addr: usize) -> bool {
      let last = self.table.count(self).checked_sub(1).and_then(|last| self.table.span(self, last));
      let first = self.table.start(self, 0);
      first.zip(last).is_some_and(|(first, (_, end))| (first..end).contains(&addr))
   }
}

#[cfg(test)]
mod tests {
   use std::borrow::Cow;

   use super::*;
   use crate::image::{
      Format,
      Segment,
   };

   fn image(format: Format, addr: usize, bytes: Vec<u8>, table: FunctionTable) -> Image<'static> {
      let mut image = Image::new("", format);
      let code = Segment { addr: 0x4000, bytes: Cow::Owned(vec![0xC3; 0x100]), executable: true, writable: false };
      let data = Segment { addr, bytes: Cow::Owned(bytes), executable: false, writable: false };
      image.segments.extend([code, data]);
      image.table = table;
      image
   }

   fn words(words: &[u32]) -> Vec<u8> {
      words.iter().flat_map(|word| word.to_le_bytes()).collect()
   }

   #[test]
   fn starts_are_steps_from_the_first_address() {
      let list = vec![0x80, 0x80, 0x01, 0x10, 0x20, 0, 0x33];
      let starts = FunctionStarts::new(0x9000, list.len(), 0);
      let image = image(Format::MachO, 0x9000, list, FunctionTable::Starts(starts));
      assert_eq!(image.functions(), [(0x4000, 0x4010), (0x4010, 0x4030), (0x4030, 0x4100)]);
      assert_eq!(image.function_bounds(0x4015), Some((0x4010, 0x4030)));
      assert_eq!(image.function_bounds(0x4100), None);
      assert_eq!((image.function_containing(0x4100), image.function_containing(0x3FFF)), (Some(0x4030), None));
      assert_eq!((image.is_function(0x4010), image.is_function(0x4011)), (true, false));
   }

   #[test]
   fn windows_tables_say_where_a_function_ends() {
      let rows = words(&[0x3000, 0x3010, 0, 0x3020, 0x3050, 0]);
      let table = Pdata::new(0x8664, 0x1000, 0x9000, rows.len()).unwrap();
      let intel = image(Format::Pe, 0x9000, rows, FunctionTable::Pdata(table));
      assert_eq!(intel.functions(), [(0x4000, 0x4010), (0x4020, 0x4050)]);
      assert_eq!((intel.function_containing(0x400F), intel.function_containing(0x4010)), (Some(0x4000), None));
      assert_eq!((intel.base(), intel.is_function(0x4020), intel.is_function(0x4010)), (0x1000, true, false));

      let rows = words(&[0x3000, 0x8018, 0x3010, 4 << 2 | 1, 0x3020, 3, 0x0004_0009]);
      let table = Pdata::new(0xAA64, 0x1000, 0x9000, 24).unwrap();
      let arm = image(Format::Pe, 0x9000, rows, FunctionTable::Pdata(table));
      assert_eq!(arm.functions(), [(0x4000, 0x4024), (0x4010, 0x4020)]);

      assert_eq!(Pdata::new(0x14C, 0x1000, 0x9000, 24), None);
      assert_eq!(Pdata::new(0x8664, 0x1000, 0x1000, 24), None);
      assert_eq!(Pdata::new(0x8664, 0x1000, 0x9000, 11), None);
   }

   #[test]
   fn unwind_rows_lead_to_the_length() {
      const AT: usize = 0x9000;
      let mut bytes = vec![0; 0x100];
      let mut put = |at: usize, part: &[u8]| bytes[at..at + part.len()].copy_from_slice(part);
      let to = |target: usize, from: usize| (target as i32 - from as i32).to_le_bytes();
      put(0, &[1, 0x1B, 0x03, 0x3B, 0, 0, 0, 0, 2, 0, 0, 0]);
      put(12, &[to(0x4000, AT), to(AT + 0x60, AT), to(0x4040, AT), to(AT + 0x80, AT)].concat());
      put(0x30, &[0x14, 0, 0, 0, 0, 0, 0, 0, 1, b'z', b'P', b'L', b'R', 0, 1, 0x78, 16, 7, 0x9B, 1, 2, 3, 4, 0x1B, 0x1B]);
      put(0x60, &[[0x14, 0, 0, 0], [0x34, 0, 0, 0], to(0x4000, AT + 0x68), [0x20, 0, 0, 0]].concat());
      put(0x80, &[[0x14, 0, 0, 0], [0x54, 0, 0, 0], to(0x4040, AT + 0x88), [0x10, 0, 0, 0]].concat());
      let mut image = image(Format::Elf, AT, bytes, FunctionTable::Unwind(Unwind::new(AT)));
      assert_eq!(image.functions(), [(0x4000, 0x4020), (0x4040, 0x4050)]);
      assert_eq!(image.function_bounds(0x401F), Some((0x4000, 0x4020)));
      assert_eq!(image.function_bounds(0x4020), None);
      assert_eq!(image.function_containing(0x4020), Some(0x4000));
      let known = [0x4000, 0x4001, 0x4020, 0x4030, 0x4050].map(|addr| image.is_function(addr));
      assert_eq!(known, [true, false, true, true, false]);

      image.segments[1].bytes.to_mut()[3] = 0;
      assert_eq!((image.functions(), image.function_containing(0x4000)), (vec![], None));
   }
}
