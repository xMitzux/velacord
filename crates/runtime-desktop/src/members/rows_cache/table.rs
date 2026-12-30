use std::{
   array,
   collections::HashSet,
   ops::Range,
   ptr,
   slice,
};

use phoenix_hook::x86::copy_from_process;

use crate::host::{
   WORD,
   nth_word,
   put_word,
};

const FREE: u8 = 0x80;
const MOST_SLOTS: usize = 1 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Table {
   tags:  usize,
   slots: usize,
}

impl Table {
   const WORDS: usize = 4;

   fn of(words: [usize; Self::WORDS]) -> Option<Self> {
      const LOWEST: usize = 0x1_0000;
      const ALIGNED: usize = 16;

      let [tags, mask, room, filled] = words;
      let slots = mask.checked_add(1)?;
      let is_table = slots.is_power_of_two()
         && slots <= MOST_SLOTS
         && tags >= LOWEST
         && tags.is_multiple_of(ALIGNED)
         && room.checked_add(filled)? <= slots;
      is_table.then_some(Self { tags, slots })
   }

   fn candidates(words: &[usize]) -> impl Iterator<Item = (usize, Self)> {
      const MOST_SEARCHED: usize = 1 << 12;

      let windows = words.array_windows().enumerate();
      windows.filter_map(|(at, &words)| {
         let table = Self::of(words)?;
         let [.., filled] = words;
         (filled > 0 && table.slots <= MOST_SEARCHED).then_some((at, table))
      })
   }

   fn holds_one_of(self, shown: &HashSet<u64>) -> bool {
      let size = self.slots * Row::BYTES;
      let Some(start) = self.tags.checked_sub(size) else {
         return false;
      };
      let read = |from, len| copy_from_process(from, len).filter(|bytes| bytes.len() == len);
      let (Some(tags), Some(rows)) = (read(self.tags, self.slots), read(start, size)) else {
         return false;
      };
      let rows = rows.rchunks_exact(Row::BYTES).zip(tags);
      let mut taken = rows.filter(|(_, tag)| tag & FREE == 0);
      taken.any(|(row, _)| Row::is_one_of(row, shown))
   }

   unsafe fn rows(self) -> impl Iterator<Item = Row> {
      let tags = ptr::with_exposed_provenance::<u8>(self.tags);
      let tags = unsafe { slice::from_raw_parts(tags, self.slots) };
      let taken = tags.iter().zip(1..).filter(|&(tag, _)| tag & FREE == 0);
      taken.map(move |(_, from_end)| {
         Row(ptr::with_exposed_provenance_mut(
            self.tags - from_end * Row::BYTES,
         ))
      })
   }
}

pub struct Row(*mut u8);

impl Row {
   const BYTES: usize = 168;
   const ENTITY: usize = 88;
   const WIDTH: usize = 160;

   fn is_one_of(bytes: &[u8], shown: &HashSet<u64>) -> bool {
      let id = bytes.first_chunk().copied().map(u64::from_ne_bytes);
      let width = bytes[Self::WIDTH..].first_chunk().copied();
      let width = width.map(f32::from_ne_bytes);
      id.is_some_and(|id| shown.contains(&id))
         && width.is_some_and(|width| (16.0..8192.0).contains(&width))
   }

   pub const fn id(&self) -> u64 {
      unsafe { nth_word(self.0, 0) as u64 }
   }

   pub fn draw_again(&self) -> (u32, u32) {
      let unknown = f32::NAN.to_ne_bytes();
      unsafe {
         self.0.add(Self::WIDTH).cast::<[u8; 4]>().write(unknown);
         let place = self.0.add(Self::ENTITY).cast::<[u32; 2]>();
         place.read_unaligned().into()
      }
   }
}

pub fn find(list: List, shown: &HashSet<u64>) -> Option<usize> {
   const SEARCHED: Range<usize> = 0x400..0x900;

   let bytes = copy_from_process(list.0.checked_add(SEARCHED.start)?, SEARCHED.len())?;
   let words = bytes.as_chunks::<WORD>().0.iter();
   let words = words
      .map(|&word| usize::from_ne_bytes(word))
      .collect::<Vec<_>>();
   let mut found = Table::candidates(&words);
   let (at, _) = found.find(|(_, table)| table.holds_one_of(shown))?;
   Some(SEARCHED.start + at * WORD)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct List(usize);

impl List {
   const WEAK: usize = WORD;
   const BORROWS: usize = 2 * WORD;

   pub const fn at(address: usize) -> Self {
      Self(address)
   }

   const fn start(self) -> *mut u8 {
      ptr::with_exposed_provenance_mut(self.0)
   }

   unsafe fn table(self, at: usize) -> Option<Table> {
      Table::of(array::from_fn(|word| unsafe {
         nth_word(self.start(), at + word * WORD)
      }))
   }

   pub unsafe fn is_alive(self, table: usize) -> bool {
      const OWNERS: Range<usize> = 1..1 << 20;

      let owners = [0, Self::WEAK].map(|count| unsafe { nth_word(self.start(), count) });
      self.0.is_multiple_of(WORD)
         && owners.iter().all(|count| OWNERS.contains(count))
         && unsafe { self.table(table) }.is_some()
   }

   pub const unsafe fn is_borrowed(self) -> bool {
      unsafe { nth_word(self.start(), Self::BORROWS) != 0 }
   }

   pub unsafe fn rows(self, table: usize) -> impl Iterator<Item = Row> {
      let table = unsafe { self.table(table) };
      table.into_iter().flat_map(|table| unsafe { table.rows() })
   }

   const unsafe fn weak(self) -> usize {
      unsafe { nth_word(self.start(), Self::WEAK) }
   }

   pub const unsafe fn keep(self) {
      unsafe { put_word(self.start(), Self::WEAK, self.weak() + 1) };
   }

   pub const unsafe fn release_hold(self) {
      let weak = unsafe { self.weak() };
      if weak > 1 {
         unsafe { put_word(self.start(), Self::WEAK, weak - 1) };
      }
   }
}

#[cfg(test)]
pub mod tests {
   use super::*;

   const USER: u64 = 1 << 60 | 77;
   const SLOTS: usize = 4;
   const AT: usize = 0x448;

   #[repr(C, align(16))]
   struct Rows {
      rows: [[u8; Row::BYTES]; SLOTS],
      tags: [u8; SLOTS],
   }

   pub struct Fake {
      list: Box<[usize; 0x120]>,
      rows: Box<Rows>,
   }

   impl Fake {
      pub fn with(users: [Option<u64>; SLOTS]) -> Self {
         let mut rows = Box::new(Rows {
            rows: [[0; Row::BYTES]; SLOTS],
            tags: [0xFF; SLOTS],
         });
         for (slot, user) in users.into_iter().enumerate() {
            let Some(user) = user else {
               continue;
            };
            let row = &mut rows.rows[SLOTS - 1 - slot];
            row[..8].copy_from_slice(&user.to_ne_bytes());
            row[Row::ENTITY..][..4].copy_from_slice(&7_u32.to_ne_bytes());
            row[Row::ENTITY + 4..][..4].copy_from_slice(&9_u32.to_ne_bytes());
            row[Row::WIDTH..][..4].copy_from_slice(&264.0_f32.to_ne_bytes());
            rows.tags[slot] = 0x12;
         }
         let mut list = Box::new([0; 0x120]);
         list[0] = 1;
         list[1] = 1;
         let table = [(&raw const rows.tags).expose_provenance(), SLOTS - 1, 1, 2];
         list[AT / WORD..][..4].copy_from_slice(&table);
         Self { list, rows }
      }

      pub fn list(&self) -> List {
         List::at(self.list.as_ptr().expose_provenance())
      }

      pub fn weak(&self) -> usize {
         self.list[1]
      }

      pub fn borrow(&mut self, count: usize) {
         self.list[2] = count;
      }

      pub fn waiting(&self) -> usize {
         let width =
            |row: &[u8; Row::BYTES]| f32::from_ne_bytes(*row[Row::WIDTH..].first_chunk().unwrap());
         let rows = self.rows.rows.iter();
         rows.filter(|row| width(row).is_nan()).count()
      }
   }

   #[test]
   fn a_table_is_only_taken_with_a_shown_row_inside() {
      let fake = Fake::with([None, Some(USER), None, None]);
      let found = |users: &[u64]| find(fake.list(), &users.iter().copied().collect());
      assert_eq!(found(&[USER]), Some(AT));
      assert_eq!(found(&[USER + 1]), None);
      for row in unsafe { fake.list().rows(AT) } {
         assert_eq!((row.id(), row.draw_again()), (USER, (7, 9)));
      }
      assert_eq!(fake.waiting(), 1);
      assert_eq!(found(&[USER]), None);
   }

   #[test]
   fn a_row_has_a_known_user_and_a_real_width() {
      let shown = HashSet::from([USER]);
      let is_row = |user: u64, width: f32| {
         let mut row = [0; Row::BYTES];
         row[..8].copy_from_slice(&user.to_ne_bytes());
         row[Row::WIDTH..][..4].copy_from_slice(&width.to_ne_bytes());
         Row::is_one_of(&row, &shown)
      };
      assert!(is_row(USER, 16.0) && is_row(USER, 8191.0));
      assert!(!is_row(USER + 1, 264.0));
      for odd in [0.0, 15.9, 8192.0, f32::INFINITY, f32::NAN] {
         assert!(!is_row(USER, odd), "{odd}");
      }
   }

   #[test]
   fn the_last_weak_count_stays() {
      let fake = Fake::with([None; SLOTS]);
      let list = fake.list();
      unsafe { list.keep() };
      assert_eq!(fake.weak(), 2);
      for _ in 0..2 {
         unsafe { list.release_hold() };
         assert_eq!(fake.weak(), 1);
      }
   }

   #[test]
   fn other_words_are_no_table() {
      let table = |words| Table::of(words).is_some();
      assert!(table([0x20_0000, 3, 1, 2]));
      assert!(table([0x20_0000, 3, 2, 2]));
      assert!(table([0x20_0000, MOST_SLOTS - 1, 1, 2]));
      for odd in [
         [0x20_0000, 2 * MOST_SLOTS - 1, 1, 2],
         [0x20_0008, 3, 1, 2],
         [0x20_0000, 4, 1, 2],
         [0x20_0000, 3, 3, 2],
         [0x1000, 3, 1, 2],
         [0x20_0000, usize::MAX, 1, 2],
         [0x20_0000, 3, usize::MAX, 2],
      ] {
         assert!(!table(odd), "{odd:x?}");
      }
      let words = [7, 0x20_0000, 3, 1, 2, 0x20_0000, 3, 3, 0];
      let at = Table::candidates(&words).map(|(at, _)| at);
      assert_eq!(at.collect::<Vec<_>>(), [1]);
   }

   #[test]
   fn a_list_without_owners_is_dead() {
      let mut fake = Fake::with([Some(USER), None, None, None]);
      assert!(unsafe { fake.list().is_alive(AT) });
      assert!(!unsafe { fake.list().is_alive(AT + WORD) });
      fake.list[0] = 0;
      assert!(!unsafe { fake.list().is_alive(AT) });
   }
}
