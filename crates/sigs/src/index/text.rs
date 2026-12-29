use std::{
   borrow::Cow,
   collections::BTreeSet,
};

use memchr::memmem;
use phoenix_hook::image::WORD;

use super::{
   CodeMap,
   FuncList,
   Isa,
};

pub const LITERAL_REACH: usize = 512;

const LONGEST: usize = 4096;

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct TextSlot {
   pub slot: usize,
   pub ptr:  usize,
   pub len:  usize,
}

#[derive(Clone, Copy, Debug)]
pub struct Location {
   pub file:   TextSlot,
   pub line:   u32,
   pub column: u32,
}

impl CodeMap<'_> {
   #[must_use]
   pub fn text(&self, needle: &[u8]) -> Vec<usize> {
      self.image.find_data(needle)
   }

   #[must_use]
   pub fn literal(&self, needle: &[u8]) -> FuncList<'_> {
      let texts = self.text(needle).into_iter();
      let sites = texts.flat_map(|text| {
         let loads = self.loads_of(text.saturating_sub(LITERAL_REACH)..text + 1);
         let closest = loads.iter().map(|&(_, target)| target).max();
         let loads = loads.into_iter();
         loads.filter(move |&(_, target)| Some(target) == closest)
      });
      self.funcs(sites.map(|(site, _)| site))
   }

   #[must_use]
   pub fn loading_every(&self, texts: &[&[u8]]) -> Vec<usize> {
      let loading = |text: &&[u8]| {
         let hits = self.text(text).into_iter();
         let sites = hits.flat_map(|hit| self.loads_of(hit..hit + 1));
         let funcs = sites.filter_map(|(site, _)| self.function(site));
         funcs.map(|func| func.start).collect::<BTreeSet<_>>()
      };
      let sets = texts.iter().map(loading);
      let shared = sets.reduce(|shared, more| &shared & &more);
      shared.unwrap_or_default().into_iter().collect()
   }

   #[must_use]
   pub fn spelled(&self, needle: &[u8]) -> FuncList<'_> {
      let loaded = self.literal(needle);
      let (words, _) = needle.as_chunks::<8>();
      if self.isa == Isa::Aarch64 || words.len() < 2 || !loaded.is_empty() {
         loaded
      } else {
         self.holding(words)
      }
   }

   #[must_use]
   pub fn holding(&self, words: &[[u8; 8]]) -> FuncList<'_> {
      let code = self
         .image
         .segments
         .iter()
         .filter(|segment| segment.holds_code);
      let first = words.first();
      let sites = code.flat_map(|segment| {
         let first = first.into_iter();
         let sites = first.flat_map(|word| numbers(&segment.bytes, word));
         sites.map(|at| segment.addr + at)
      });
      self.funcs(sites).filter(|func| {
         let code = self.image.read(func.start, func.size());
         let holds = |word| code.is_some_and(|code| numbers(code, word).next().is_some());
         words.iter().all(holds)
      })
   }

   fn str_at(&self, slot: usize) -> Option<TextSlot> {
      let len = self.image.read_usize(slot + WORD)?;
      let ptr = self.image.read_usize(slot)?;
      (len <= LONGEST).then_some(TextSlot { slot, ptr, len })
   }

   pub fn strs(&self) -> &[TextSlot] {
      self.strs.get_or_init(|| {
         let mut strs = self.collect_strs();
         strs.sort_unstable_by_key(|text| (text.ptr, text.slot));
         Cow::Owned(strs)
      })
   }

   fn collect_strs(&self) -> Vec<TextSlot> {
      let data = self
         .image
         .segments
         .iter()
         .filter(|segment| !segment.holds_code);
      let strs = data.flat_map(|segment| {
         let words = segment.bytes.as_chunks::<WORD>().0;
         let pairs = words.array_windows::<2>().enumerate();
         pairs.filter_map(move |(at, [ptr, len])| {
            let len = usize::from_le_bytes(*len);
            if !(1..=LONGEST).contains(&len) {
               return None;
            }
            let ptr = usize::from_le_bytes(*ptr);
            let text = str::from_utf8(self.image.read(ptr, len)?);
            text.is_ok().then_some(TextSlot {
               slot: segment.addr + at * WORD,
               ptr,
               len,
            })
         })
      });
      strs.collect()
   }

   pub fn strs_over(&self, addr: usize) -> impl Iterator<Item = TextSlot> + '_ {
      let strs = self.strs();
      let from = strs.partition_point(|text| text.ptr + LONGEST <= addr);
      let near = strs[from..].iter().take_while(move |text| text.ptr <= addr);
      near.copied().filter(move |text| addr < text.ptr + text.len)
   }

   #[must_use]
   pub fn str_of(&self, text: TextSlot) -> &str {
      let bytes = self.image.read(text.ptr, text.len).unwrap_or_default();
      str::from_utf8(bytes).unwrap_or_default()
   }

   fn location(&self, file: TextSlot) -> Option<Location> {
      const LINES: std::ops::Range<u32> = 1..1_000_000;
      const COLUMNS: std::ops::Range<u32> = 1..1_000;
      let path = self.image.read(file.ptr, file.len)?;
      let place = file.slot + 2 * WORD;
      if !path.ends_with(b".rs") {
         return None;
      }
      let line = self
         .image
         .read_u32(place)
         .filter(|line| LINES.contains(line))?;
      let column = self.image.read_u32(place + 4);
      let column = column.filter(|column| COLUMNS.contains(column))?;
      Some(Location { file, line, column })
   }

   pub fn locations(&self) -> impl Iterator<Item = Location> + '_ {
      let files = self.strs().iter();
      files.filter_map(|file| self.location(*file))
   }

   #[must_use]
   pub fn location_at(&self, addr: usize) -> Option<Location> {
      self.location(self.str_at(addr)?)
   }

   fn loading_paths(&self, wanted: impl Fn(&str) -> bool) -> FuncList<'_> {
      let places = self
         .locations()
         .filter(|place| wanted(self.str_of(place.file)));
      self.funcs(places.flat_map(|place| self.uses(place.file.slot)))
   }

   #[must_use]
   pub fn source(&self, suffix: &str) -> FuncList<'_> {
      let whole = self.loading_paths(|path| ends_with(path, suffix));
      if whole.is_empty() {
         self.loading_paths(|path| is_under(path, suffix))
      } else {
         whole
      }
   }

   #[must_use]
   pub fn module(&self, suffix: &str) -> FuncList<'_> {
      self.loading_paths(|path| ends_with(path, suffix) || is_under(path, suffix))
   }

   #[must_use]
   pub fn tracing(&self, target: &str) -> FuncList<'_> {
      const NAME_AT: usize = 2;
      const FIELDS: usize = 6;
      const NEAR: usize = 14;
      let width = WORD;
      let texts = self.text(target.as_bytes()).into_iter();
      let texts = texts.flat_map(|text| self.strs_over(text).filter(move |slot| slot.ptr == text));
      let named = texts.filter(|text| text.len == target.len());
      let sites = named.flat_map(|text| {
         let name = text.slot.saturating_sub(NAME_AT * width);
         let metadata = name.saturating_sub(FIELDS * width)..name + 1;
         let words = (name..name + NEAR * width).step_by(width);
         let callsites = words.filter_map(|word| self.image.read_usize(word));
         let callsites = callsites.filter(move |callsite| {
            let mut fields = (0..FIELDS).map(|field| callsite + field * width);
            fields.any(|field| {
               let field = self.image.read_usize(field);
               field.is_some_and(|field| metadata.contains(&field))
            })
         });
         callsites.flat_map(|callsite| self.uses(callsite))
      });
      self.funcs(sites)
   }
}

fn numbers<'c>(code: &'c [u8], number: &'c [u8; 8]) -> impl Iterator<Item = usize> + 'c {
   let hits = memmem::find_iter(code, number);
   hits.filter(|&at| matches!(code[..at], [.., 0x48 | 0x49, 0xB8..=0xBF]))
}

fn is_same(path: &[u8], wanted: &[u8]) -> bool {
   path.len() == wanted.len()
      && path
         .iter()
         .zip(wanted)
         .all(|(&byte, &wanted)| byte == wanted || (byte, wanted) == (b'\\', b'/'))
}

fn ends_with(path: &str, suffix: &str) -> bool {
   let start = path.len().checked_sub(suffix.len());
   start.is_some_and(|start| is_same(&path.as_bytes()[start..], suffix.as_bytes()))
}

fn is_under(path: &str, file: &str) -> bool {
   let folder = file.strip_suffix(".rs").map(|module| format!("{module}/"));
   folder.is_some_and(|folder| {
      let mut parts = path.as_bytes().windows(folder.len());
      parts.any(|part| is_same(part, folder.as_bytes()))
   })
}
