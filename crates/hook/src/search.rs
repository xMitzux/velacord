use std::{
   collections::HashMap,
   iter,
   ops::Range,
   sync::{
      Mutex,
      PoisonError,
   },
};

use memchr::memmem::{
   self,
   Finder,
};

use crate::{
   image::{
      Format,
      Image,
      MappedPart,
      WORD,
   },
   parallel,
   pattern::Pattern,
};

const PIECE: usize = 8 << 20;

#[derive(Default)]
pub struct Remembered(Mutex<HashMap<Vec<u8>, Vec<usize>>>);

impl Remembered {
   pub fn clear(&self) {
      *self.0.lock().unwrap_or_else(PoisonError::into_inner) = HashMap::new();
   }
}

pub struct Needle<'n> {
   finder: Finder<'n>,
   len:    usize,
   repeat: usize,
}

impl<'n> Needle<'n> {
   pub fn new(bytes: &'n [u8]) -> Option<Self> {
      let len = bytes.len();
      let repeat = (1..len).find(|shift| bytes[*shift..] == bytes[..len - shift]).unwrap_or(len);
      (len > 0).then(|| Self { finder: Finder::new(bytes), len, repeat })
   }

   pub fn everywhere<'h>(&'h self, bytes: &'h [u8]) -> impl Iterator<Item = usize> + 'h {
      let mut from = 0;
      iter::from_fn(move || {
         let hit = from + self.finder.find(bytes.get(from..)?)?;
         from = hit + self.repeat;
         Some(hit)
      })
   }

   fn overlaps_itself(&self) -> bool {
      self.repeat < self.len
   }
}

struct Piece<'s> {
   segment: &'s MappedPart<'s>,
   starts:  Range<usize>,
}

fn search(segments: &[&MappedPart<'_>], bytes: &[u8], piece: usize) -> Vec<usize> {
   let Some(needle) = &Needle::new(bytes) else {
      return Vec::new();
   };
   let piece = if needle.overlaps_itself() { usize::MAX } else { piece };
   let pieces: Vec<Piece<'_>> = segments
      .iter()
      .flat_map(|&segment| {
         let len = segment.bytes.len();
         (0..len).step_by(piece).map(move |from| Piece { segment, starts: from..len.min(from.saturating_add(piece)) })
      })
      .collect();
   let bytes: usize = pieces.iter().map(|piece| piece.starts.len()).sum();
   let hits = parallel::each(&pieces, bytes.div_ceil(PIECE), |Piece { segment, starts }| {
      let reach = segment.bytes.len().min(starts.end.saturating_add(needle.len - 1));
      let hits = needle.finder.find_iter(&segment.bytes[starts.start..reach]);
      hits.map(|hit| segment.addr + starts.start + hit).collect::<Vec<usize>>()
   });
   hits.concat()
}

impl Image<'_> {
   #[must_use]
   pub fn find_bytes(&self, bytes: &[u8]) -> Vec<usize> {
      search(&self.segments.iter().collect::<Vec<_>>(), bytes, PIECE)
   }

   pub fn each_match<'a>(&'a self, bytes: &'a [u8]) -> impl Iterator<Item = usize> + 'a {
      let segments = self.segments.iter().filter(|_| !bytes.is_empty());
      segments.flat_map(|segment| memmem::find_iter(&segment.bytes, bytes).map(|hit| segment.addr + hit))
   }

   #[must_use]
   pub fn search_data(&self, bytes: &[u8]) -> Vec<usize> {
      let remembered = || self.remembered.0.lock().unwrap_or_else(PoisonError::into_inner);
      if let Some(hits) = remembered().get(bytes) {
         return hits.clone();
      }
      let code_too = self.format != Format::MachO;
      let segments: Vec<_> = self.segments.iter().filter(|segment| code_too || !segment.holds_code).collect();
      let hits = search(&segments, bytes, PIECE);
      remembered().insert(bytes.to_vec(), hits.clone());
      hits
   }

   #[must_use]
   pub fn words_leading_to(&self, target: usize) -> Vec<usize> {
      let data: Vec<_> = self.segments.iter().filter(|segment| !segment.holds_code).collect();
      let mut slots = search(&data, &target.to_le_bytes(), PIECE);
      slots.retain(|slot| slot.is_multiple_of(WORD));
      slots
   }

   #[must_use]
   pub fn scan(&self, pattern: Pattern) -> Vec<usize> {
      let mut found = Vec::new();
      for segment in self.code() {
         found.extend(pattern.find_in(&segment.bytes).into_iter().map(|at| segment.addr + at));
      }
      found
   }

   #[must_use]
   pub fn relative_references(&self, targets: Range<usize>) -> Vec<(usize, usize)> {
      const FIELD: usize = size_of::<i32>();
      let mut found = Vec::new();
      for segment in self.code() {
         let mut next = segment.addr + FIELD;
         for field in segment.bytes.array_windows::<FIELD>() {
            let target = next.wrapping_add_signed(i32::from_le_bytes(*field) as isize);
            if targets.contains(&target) {
               found.push((next - FIELD, target));
            }
            next += 1;
         }
      }
      found
   }
}

#[cfg(test)]
mod tests {
   use std::borrow::Cow;

   use super::*;

   fn segment(addr: usize, bytes: Vec<u8>) -> MappedPart<'static> {
      MappedPart { addr, bytes: Cow::Owned(bytes), holds_code: false, writable: false }
   }

   fn one_by_one(segments: &[MappedPart<'_>], needle: &[u8]) -> Vec<usize> {
      let mut found = Vec::new();
      for segment in segments {
         let mut at = 0;
         while at + needle.len() <= segment.bytes.len() {
            if segment.bytes[at..].starts_with(needle) {
               found.push(segment.addr + at);
               at += needle.len();
            } else {
               at += 1;
            }
         }
      }
      found
   }

   #[test]
   fn pieces_of_any_size_find_the_same() {
      let mut dice = 7_u32;
      let mut text = |len: usize| -> Vec<u8> {
         let mut roll = || {
            dice = dice.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            if dice >> 16 & 3 == 0 { b'b' } else { b'a' }
         };
         (0..len).map(|_| roll()).collect()
      };
      let segments = [segment(0x400, text(700)), segment(0x900, text(0)), segment(0x900, text(1300)), segment(0x2000, text(2))];
      let all: Vec<&MappedPart<'_>> = segments.iter().collect();
      for needle in [&b"a"[..], b"b", b"aa", b"aaa", b"abab", b"abaab", b"baaaaaab", &[b'a'; 12]] {
         let expected = one_by_one(&segments, needle);
         for piece in [1, 2, 3, 11, 64, 699, 700, 701, usize::MAX] {
            assert_eq!(search(&all, needle, piece), expected, "{needle:?} in pieces of {piece}");
         }
      }
   }

   #[test]
   fn big_segments_are_searched_by_several_threads() {
      let mut bytes = vec![0; 3 * PIECE];
      let places = [0, PIECE - 3, PIECE + 1, 2 * PIECE - 1, 3 * PIECE - 4];
      for at in places {
         bytes[at..at + 4].copy_from_slice(b"here");
      }
      let mut image = Image::new("", Format::Pe);
      image.segments.push(segment(0x1000, bytes));
      let expected = places.map(|at| 0x1000 + at);
      assert_eq!(image.find_bytes(b"here"), expected);
      assert_eq!(image.each_match(b"here").collect::<Vec<_>>(), expected);
      assert_eq!(image.find_bytes(b""), [0; 0]);
   }

   #[test]
   fn data_leaves_out_code_on_macos_and_is_remembered() {
      for (format, expected) in [(Format::Elf, &[0x101, 0x201][..]), (Format::Pe, &[0x101, 0x201]), (Format::MachO, &[0x201])] {
         let mut image = Image::new("", format);
         image.segments.extend([segment(0x100, b".name".to_vec()), segment(0x200, b".name".to_vec())]);
         image.segments[0].holds_code = true;
         assert_eq!(image.search_data(b"name"), expected);
         image.segments.clear();
         assert_eq!(image.search_data(b"name"), expected);
      }
   }

   #[test]
   fn pointers_sit_on_whole_words_outside_code() {
      let word = 0x1122_3344_5566_7788_usize;
      let mut bytes = vec![0; 24];
      bytes[8..16].copy_from_slice(&word.to_le_bytes());
      let mut shifted = vec![0; 24];
      shifted[3..11].copy_from_slice(&word.to_le_bytes());
      let mut image = Image::new("", Format::Pe);
      image.segments.extend([segment(0x100, bytes.clone()), segment(0x200, shifted), segment(0x300, bytes)]);
      image.segments[2].holds_code = true;
      assert_eq!(image.words_leading_to(word), [0x108]);
   }

   #[test]
   fn a_reference_counts_from_the_end_of_its_field() {
      let mut image = Image::new("", Format::Pe);
      let mut bytes = vec![0x90; 16];
      bytes[4..8].copy_from_slice(&(-0x20_i32).to_le_bytes());
      image.segments.push(segment(0x1000, bytes));
      image.segments[0].holds_code = true;
      assert_eq!(image.relative_references(0xFE8..0xFE9), [(0x1004, 0xFE8)]);
      assert_eq!(image.scan(Pattern::new("E0 FF FF FF")), [0x1004]);
   }
}
