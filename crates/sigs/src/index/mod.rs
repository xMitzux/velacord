pub mod flow;
pub mod op;
pub(crate) mod thumb;

use std::{
   borrow::Cow,
   marker::PhantomData,
   ops::Range,
   sync::OnceLock,
};

use phoenix_hook::{
   arm64::Insn,
   image::Image,
   sorted,
};

pub use crate::index::op::{
   Isa,
   Native,
   Op,
   Reg,
   Step,
   Value,
};
use crate::{
   Found,
   one,
   registry::GatewayRegistry,
};

pub(crate) const LITERAL_REACH: usize = 512;

const MAX_STR: usize = 4096;

struct Refs(Cow<'static, [u64]>);

struct Tables {
   calls: Refs,
   addrs: Refs,
}

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct StrSlot {
   pub slot: usize,
   pub ptr:  usize,
   pub len:  usize,
}

pub const PARTS_VERSION: u32 = 1;

#[derive(Clone, Copy)]
#[repr(C)]
pub struct Parts {
   pub version:       u32,
   pub base:          usize,
   pub functions:     *const [usize; 2],
   pub functions_len: usize,
   pub calls:         *const u64,
   pub calls_len:     usize,
   pub addrs:         *const u64,
   pub addrs_len:     usize,
   pub strs:          *const StrSlot,
   pub strs_len:      usize,
}

pub struct Shared<'ix> {
   _spans: Vec<[usize; 2]>,
   parts:  Parts,
   _index: PhantomData<&'ix ()>,
}

impl Shared<'_> {
   #[must_use]
   pub const fn parts(&self) -> &Parts {
      &self.parts
   }
}

pub struct Index<'img> {
   pub image: &'img Image<'img>,
   pub isa:   Isa,
   functions: Vec<(usize, usize)>,
   base:      usize,
   tables:    OnceLock<Tables>,
   strs:      OnceLock<Cow<'static, [StrSlot]>>,
   registry:  OnceLock<Found<GatewayRegistry>>,
}

impl<'img> Index<'img> {
   pub(crate) fn outlined(&self, target: usize, most: usize) -> Option<Vec<Step>> {
      const LONGEST: usize = 48;
      if self.isa != Isa::Aarch64 {
         return None;
      }
      if self.image.function_starts.is_none() {
         return self.outlined_elf(target, true);
      }
      let callee = self.function(target)?;
      if callee.size() > LONGEST * 4 {
         return None;
      }
      let mut steps = op::decode(self.image, self.isa, target, callee.end);
      let end = steps
         .iter()
         .position(|step| matches!(step.op, Op::Jump(_) | Op::Ret | Op::Call(_) | Op::Branch(_)))?;
      if !matches!(steps[end].op, Op::Jump(_) | Op::Ret) {
         return None;
      }
      steps.truncate(end + 1);
      if callee.size() > most * 4 && !borrows_frame(&steps) {
         return None;
      }
      if let [
         Step {
            op: Op::Jump(tail), ..
         },
      ] = steps[..]
         && tail != target
         && let Some(stub) = self.outlined(tail, most)
      {
         return Some(stub);
      }
      Some(steps)
   }

   fn outlined_elf(&self, target: usize, veneer: bool) -> Option<Vec<Step>> {
      const MOST: usize = 12;
      let inner = |tail: usize| {
         self
            .function(target)
            .is_some_and(|func| (func.start..func.end).contains(&tail))
      };
      let mut steps = Vec::new();
      for step in op::decode_head(self.image, self.isa, target, target + MOST * 4, MOST) {
         match step.native {
            op::Native::Arm64(Insn::Br { .. }) => {
               steps.push(step);
               return Some(steps);
            },
            op::Native::Arm64(Insn::Blr { .. }) => return None,
            _ => {},
         }
         match step.op {
            Op::Jump(tail) if inner(tail) => return None,
            Op::Jump(tail) if steps.is_empty() && veneer && tail != target => {
               return self.outlined_elf(tail, false).or_else(|| Some(vec![step]));
            },
            Op::Jump(_) | Op::Ret => {
               steps.push(step);
               return Some(steps);
            },
            Op::Call(_) | Op::Branch(_) => return None,
            _ if step.writeback.is_some()
               && !(step.op == Op::Other
                  && step.writes == 0
                  && matches!(step.writeback, Some((31, _)))) =>
            {
               return None;
            },
            _ => steps.push(step),
         }
      }
      None
   }

   #[must_use]
   pub fn new(image: &'img Image<'img>, isa: Isa) -> Self {
      let base = image
         .segments
         .iter()
         .map(|segment| segment.addr)
         .min()
         .unwrap_or(0);
      let mut index = Self {
         image,
         isa,
         functions: image.functions(),
         base,
         tables: OnceLock::new(),
         strs: OnceLock::new(),
         registry: OnceLock::new(),
      };
      index.add_leaves();
      index
   }

   fn add_leaves(&mut self) {
      let tables = self.build_tables(&self.functions);
      let unlisted = self.unlisted_calls();
      let calls = if unlisted.is_empty() {
         Cow::Borrowed(&tables.calls.0[..])
      } else {
         Cow::Owned(sorted::join(vec![tables.calls.0.to_vec(), unlisted]))
      };
      let (mut leaves, mut splits, mut listed, mut previous) = (Vec::new(), Vec::new(), 0, None);
      for r in calls.iter() {
         let target = self.base + (r >> 32) as usize;
         if previous.replace(target) == Some(target) {
            continue;
         }
         while self
            .functions
            .get(listed)
            .is_some_and(|&(start, _)| start <= target)
         {
            listed += 1;
         }
         let inside = listed
            .checked_sub(1)
            .filter(|&last| target < self.functions[last].1);
         match inside {
            None if self.image.is_code(target) => leaves.push(target),
            Some(last) if self.functions[last].0 != target && self.thumb_prologue(target) => {
               splits.push(target);
            },
            _ => {},
         }
      }
      self.split_at(&splits);
      let mut added = Vec::with_capacity(leaves.len());
      for (at, &start) in leaves.iter().enumerate() {
         let next_listed = self.functions[self
            .functions
            .partition_point(|&(listed, _)| listed <= start)..]
            .first()
            .map_or(usize::MAX, |&(listed, _)| listed);
         let next_leaf = leaves.get(at + 1).copied().unwrap_or(usize::MAX);
         let segment_end = self
            .image
            .segments
            .iter()
            .find(|segment| segment.executable && segment.contains(start))
            .map_or(start, |segment| segment.addr + segment.bytes.len());
         let end = next_listed.min(next_leaf).min(segment_end);
         if end > start {
            added.push((start, end));
         }
      }
      if added.is_empty() {
         drop(self.tables.set(tables));
         return;
      }
      let more = self.build_tables(&added);
      let tables = Tables {
         calls: Refs(Cow::Owned(sorted::join(vec![
            tables.calls.0.into_owned(),
            more.calls.0.into_owned(),
         ]))),
         addrs: Refs(Cow::Owned(sorted::join(vec![
            tables.addrs.0.into_owned(),
            more.addrs.0.into_owned(),
         ]))),
      };
      self.functions.extend(added);
      self.functions.sort_unstable();
      drop(self.tables.set(tables));
   }

   fn unlisted_calls(&self) -> Vec<u64> {
      const PIECE: usize = 1 << 16;
      if self.isa != Isa::Aarch64
         || self.image.eh_frame_hdr.is_none()
         || self.image.function_starts.is_some()
         || self.image.pdata.is_some()
      {
         return Vec::new();
      }
      let pieces = self
         .functions
         .windows(2)
         .flat_map(|pair| {
            let (from, to) = (pair[0].1.next_multiple_of(4), pair[1].0);
            (from..to)
               .step_by(PIECE)
               .map(move |at| (at, (at + PIECE).min(to)))
         })
         .collect::<Vec<_>>();
      let base = self.base;
      let found = across(&pieces, |part| {
         let (mut calls, mut steps) = (Vec::new(), Vec::new());
         for &(start, end) in part {
            op::decode_into(
               self.image,
               self.isa,
               start,
               end,
               usize::MAX,
               false,
               &mut steps,
            );
            calls.extend(steps.iter().filter_map(|step| {
               let Op::Call(target) = step.op else {
                  return None;
               };
               let site = u32::try_from(step.at.checked_sub(base)?).ok()?;
               let target = u32::try_from(target.checked_sub(base)?).ok()?;
               Some(u64::from(target) << 32 | u64::from(site))
            }));
         }
         calls.sort_unstable();
         calls
      });
      sorted::join(found)
   }

   fn thumb_prologue(&self, addr: usize) -> bool {
      if self.isa != Isa::Thumb2 {
         return false;
      }
      let Some(&[lo, hi, lo2, hi2]) = self.image.read(addr, 4) else {
         return false;
      };
      let (first, second) = (u16::from_le_bytes([lo, hi]), u16::from_le_bytes([lo2, hi2]));
      first & 0xFF00 == 0xB500 || (first == 0xE92D && second & 0x4000 != 0)
   }

   fn split_at(&mut self, splits: &[usize]) {
      if splits.is_empty() {
         return;
      }
      let mut split = Vec::with_capacity(self.functions.len() + splits.len());
      let mut next = splits.iter().copied().peekable();
      for &(start, end) in &self.functions {
         let mut from = start;
         while let Some(at) = next.next_if(|&at| at < end) {
            if at > from {
               split.push((from, at));
               from = at;
            }
         }
         split.push((from, end));
      }
      self.functions = split;
   }

   #[must_use]
   pub fn function(&self, addr: usize) -> Option<Func<'_>> {
      let index = self
         .functions
         .partition_point(|&(start, _)| start <= addr)
         .checked_sub(1)?;
      let (start, end) = self.functions[index];
      (addr < end).then_some(Func {
         ix: self,
         start,
         end,
      })
   }

   #[must_use]
   pub fn is_block_copy(&self, addr: usize) -> bool {
      self.func(addr).is_ok_and(|func| {
         func.steps().iter().take(8).any(|step| {
            matches!(
               step.native,
               op::Native::Arm64(Insn::Other(word)) if word & 0xFFFF_FFE0 == 0xCB01_0000
            )
         })
      })
   }

   pub fn func(&self, start: usize) -> Found<Func<'_>> {
      self
         .function(start)
         .filter(|func| func.start == start)
         .ok_or_else(|| format!("{start:#x} starts no function"))
   }

   pub fn funcs(&self, sites: impl IntoIterator<Item = usize>) -> Funcs<'_> {
      let mut list = sites
         .into_iter()
         .filter_map(|site| self.function(site))
         .collect::<Vec<Func<'_>>>();
      list.sort_unstable_by_key(|func| func.start);
      list.dedup_by_key(|func| func.start);
      Funcs { list }
   }

   pub fn registry(&self) -> Found<&GatewayRegistry> {
      self
         .registry
         .get_or_init(|| GatewayRegistry::locate(self.image).map_err(|err| err.to_string()))
         .as_ref()
         .map_err(Clone::clone)
   }

   fn tables(&self) -> &Tables {
      self
         .tables
         .get_or_init(|| self.build_tables(&self.functions))
   }

   fn build_tables(&self, functions: &[(usize, usize)]) -> Tables {
      let pack = |site: usize, target: usize| -> Option<u64> {
         let site = u32::try_from(site.checked_sub(self.base)?).ok()?;
         let target = u32::try_from(target.checked_sub(self.base)?).ok()?;
         Some(u64::from(target) << 32 | u64::from(site))
      };
      let (calls, addrs): (Vec<_>, Vec<_>) = across(functions, |part| {
         let (mut calls, mut addrs) = (Vec::new(), Vec::new());
         let mut steps = Vec::new();
         for &(start, end) in part {
            op::decode_into(self.image, self.isa, start, end, usize::MAX, false, &mut steps);
            for &step in &steps {
               match step.op {
                  Op::Call(target) => calls.extend(pack(step.at, target)),
                  Op::Jump(target) if !(start..end).contains(&target) => {
                     calls.extend(pack(step.at, target));
                  },
                  Op::Addr { target, .. } | Op::Global { target, .. } => {
                     addrs.extend(pack(step.at, target));
                  },
                  _ => {},
               }
            }
         }
         calls.sort_unstable();
         addrs.sort_unstable();
         (calls, addrs)
      })
      .into_iter()
      .unzip();
      Tables {
         calls: Refs(Cow::Owned(sorted::join(calls))),
         addrs: Refs(Cow::Owned(sorted::join(addrs))),
      }
   }

   pub fn warm(&self) {
      self.tables();
      self.strs();
   }

   #[must_use]
   pub fn share(&self) -> Shared<'_> {
      self.warm();
      let spans = self
         .functions
         .iter()
         .map(|&span| <[usize; 2]>::from(span))
         .collect::<Vec<_>>();
      let tables = self.tables();
      let strs = self.strs();
      let parts = Parts {
         version:       PARTS_VERSION,
         base:          self.base,
         functions:     spans.as_ptr(),
         functions_len: spans.len(),
         calls:         tables.calls.0.as_ptr(),
         calls_len:     tables.calls.0.len(),
         addrs:         tables.addrs.0.as_ptr(),
         addrs_len:     tables.addrs.0.len(),
         strs:          strs.as_ptr(),
         strs_len:      strs.len(),
      };
      Shared {
         _spans: spans,
         parts,
         _index: PhantomData,
      }
   }

   pub unsafe fn from_parts(
      image: &'img Image<'img>,
      isa: Isa,
      parts: &'static Parts,
   ) -> Found<Self> {
      const unsafe fn slice<T>(ptr: *const T, len: usize) -> &'static [T] {
         if len == 0 || ptr.is_null() {
            return &[];
         }
         unsafe { std::slice::from_raw_parts(ptr, len) }
      }
      if parts.version != PARTS_VERSION {
         return Err(format!(
            "the index is version {}, this copy reads {PARTS_VERSION}",
            parts.version
         ));
      }
      let base = image
         .segments
         .iter()
         .map(|segment| segment.addr)
         .min()
         .unwrap_or(0);
      if parts.base != base {
         return Err(format!(
            "the index covers {:#x}, not this image at {base:#x}",
            parts.base
         ));
      }
      let (functions, calls, addrs, strs) = unsafe {
         (
            slice(parts.functions, parts.functions_len),
            slice(parts.calls, parts.calls_len),
            slice(parts.addrs, parts.addrs_len),
            slice(parts.strs, parts.strs_len),
         )
      };
      let index = Self {
         image,
         isa,
         functions: functions
            .iter()
            .map(|&span| <(usize, usize)>::from(span))
            .collect(),
         base,
         tables: OnceLock::new(),
         strs: OnceLock::new(),
         registry: OnceLock::new(),
      };
      drop(index.tables.set(Tables {
         calls: Refs(Cow::Borrowed(calls)),
         addrs: Refs(Cow::Borrowed(addrs)),
      }));
      drop(index.strs.set(Cow::Borrowed(strs)));
      Ok(index)
   }

   fn range(&self, refs: &Refs, targets: Range<usize>) -> impl Iterator<Item = (usize, usize)> {
      let rva = |addr: usize| {
         u64::try_from(addr.saturating_sub(self.base))
            .unwrap_or(u64::MAX)
            .min(u64::from(u32::MAX) + 1)
      };
      let (low, high) = (rva(targets.start), rva(targets.end));
      let start = refs.0.partition_point(|&r| r >> 32 < low);
      let end = refs.0.partition_point(|&r| r >> 32 < high);
      refs.0[start..end].iter().map(|&r| {
         (
            self.base + (r & 0xFFFF_FFFF) as usize,
            self.base + (r >> 32) as usize,
         )
      })
   }

   #[must_use]
   pub fn loaders(&self, targets: Range<usize>) -> Funcs<'_> {
      self.funcs(
         self
            .range(&self.tables().addrs, targets)
            .map(|(site, _)| site),
      )
   }

   #[must_use]
   pub fn flat_loaders(&self, targets: Range<usize>) -> Funcs<'_> {
      let sites = self.loaders(targets).into_iter().flat_map(|func| {
         if self.outlined(func.start, 12).is_some() {
            self.call_sites(func.start)
         } else {
            vec![func.start]
         }
      });
      self.funcs(sites.collect::<Vec<_>>())
   }

   pub fn loads_of(&self, targets: Range<usize>) -> Vec<(usize, usize)> {
      self.range(&self.tables().addrs, targets).collect()
   }

   pub fn each_load(&self, targets: Range<usize>) -> impl Iterator<Item = (usize, usize)> + '_ {
      self.range(&self.tables().addrs, targets)
   }

   pub fn all_calls(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
      self.range(&self.tables().calls, 0..usize::MAX)
   }

   pub fn call_sites(&self, callee: usize) -> Vec<usize> {
      self
         .range(&self.tables().calls, callee..callee + 1)
         .map(|(site, _)| site)
         .collect()
   }

   #[must_use]
   pub fn heads(&self, steps: usize, keep: impl Fn(&[Step]) -> bool + Sync) -> Funcs<'_> {
      let bytes = steps
         * match self.isa {
            Isa::Aarch64 | Isa::Thumb2 => 4,
            #[cfg(desktop_locators)]
            Isa::X86_64 { .. } => 15,
         };
      let starts = across(&self.functions, |part| {
         let mut head = Vec::new();
         part
            .iter()
            .filter(|&&(start, end)| {
               op::decode_into(
                  self.image,
                  self.isa,
                  start,
                  end.min(start + bytes),
                  steps,
                  true,
                  &mut head,
               );
               keep(&head)
            })
            .map(|&(start, _)| start)
            .collect::<Vec<_>>()
      })
      .into_iter()
      .flatten()
      .collect::<Vec<usize>>();
      self.funcs(starts)
   }

   #[must_use]
   pub fn text(&self, needle: &[u8]) -> Vec<usize> {
      self.image.find_data(needle)
   }

   #[must_use]
   pub fn literal(&self, needle: &[u8]) -> Funcs<'_> {
      let mut sites = Vec::new();
      for hit in self.text(needle) {
         let loads = self.loads_of(hit.saturating_sub(LITERAL_REACH)..hit + 1);
         let Some(closest) = loads.iter().map(|&(_, target)| target).max() else {
            continue;
         };
         sites.extend(
            loads
               .iter()
               .filter(|&&(_, target)| target == closest)
               .map(|&(site, _)| site),
         );
      }
      self.funcs(sites)
   }

   #[must_use]
   pub fn spelled(&self, needle: &[u8]) -> Funcs<'_> {
      let loaded = self.literal(needle);
      let (words, _) = needle.as_chunks::<8>();
      if !loaded.is_empty() || matches!(self.isa, Isa::Aarch64 | Isa::Thumb2) || words.len() < 2 {
         return loaded;
      }
      self.holding(words)
   }

   #[must_use]
   pub fn holding(&self, words: &[[u8; 8]]) -> Funcs<'_> {
      let Some(first) = words.first() else {
         return self.funcs(Vec::new());
      };
      let mut sites = Vec::new();
      for segment in self
         .image
         .segments
         .iter()
         .filter(|segment| segment.executable)
      {
         sites.extend(immediates(&segment.bytes, first).map(|at| segment.addr + at));
      }
      let mut held = self.funcs(sites);
      held.list.retain(|func| {
         self
            .image
            .read(func.start, func.size())
            .is_some_and(|code| {
               words
                  .iter()
                  .all(|word| immediates(code, word).next().is_some())
            })
      });
      held
   }

   pub fn strs(&self) -> &[StrSlot] {
      self.strs.get_or_init(|| {
         let width = self.image.pointer_width;
         let word = |bytes: &[u8]| -> usize {
            let mut raw = [0u8; 8];
            raw[..width].copy_from_slice(&bytes[..width]);
            usize::try_from(u64::from_le_bytes(raw)).unwrap_or(usize::MAX)
         };
         let mut found = Vec::new();
         for segment in self
            .image
            .segments
            .iter()
            .filter(|segment| !segment.executable)
         {
            let words = segment.bytes.len() / width;
            for index in 0..words.saturating_sub(1) {
               let at = index * width;
               let len = word(&segment.bytes[at + width..]);
               if !(1..=MAX_STR).contains(&len) {
                  continue;
               }
               let ptr = word(&segment.bytes[at..]);
               if let Some(bytes) = self.image.read(ptr, len)
                  && std::str::from_utf8(bytes).is_ok()
               {
                  found.push(StrSlot {
                     slot: segment.addr + at,
                     ptr,
                     len,
                  });
               }
            }
         }
         found.sort_unstable_by_key(|slot| (slot.ptr, slot.slot));
         Cow::Owned(found)
      })
   }

   pub fn strs_over(&self, addr: usize) -> impl Iterator<Item = StrSlot> + '_ {
      let strs = self.strs();
      let end = strs.partition_point(|slot| slot.ptr <= addr);
      let start = strs.partition_point(|slot| slot.ptr + MAX_STR <= addr);
      strs[start..end]
         .iter()
         .copied()
         .filter(move |slot| addr < slot.ptr + slot.len)
   }

   #[must_use]
   pub fn str_of(&self, slot: StrSlot) -> &str {
      self
         .image
         .read(slot.ptr, slot.len)
         .and_then(|bytes| std::str::from_utf8(bytes).ok())
         .unwrap_or_default()
   }

   pub fn locations(&self) -> impl Iterator<Item = Location> + '_ {
      let width = self.image.pointer_width;
      self.strs().iter().filter_map(move |&file| {
         let bytes = self.image.read(file.ptr, file.len)?;
         if !bytes.ends_with(b".rs") {
            return None;
         }
         let line = self.image.read_u32(file.slot + 2 * width)?;
         let column = self.image.read_u32(file.slot + 2 * width + 4)?;
         ((1..1_000_000).contains(&line) && (1..1_000).contains(&column)).then_some(Location {
            file,
            line,
            column,
         })
      })
   }

   #[must_use]
   pub fn location_at(&self, addr: usize) -> Option<Location> {
      let width = self.image.pointer_width;
      let file = StrSlot {
         slot: addr,
         ptr:  self.image.read_usize(addr)?,
         len:  self.image.read_usize(addr + width)?,
      };
      if file.len > MAX_STR || !self.image.read(file.ptr, file.len)?.ends_with(b".rs") {
         return None;
      }
      let line = self.image.read_u32(addr + 2 * width)?;
      let column = self.image.read_u32(addr + 2 * width + 4)?;
      ((1..1_000_000).contains(&line) && (1..1_000).contains(&column)).then_some(Location {
         file,
         line,
         column,
      })
   }

   #[must_use]
   pub fn source(&self, suffix: &str) -> Funcs<'_> {
      let file = self.located(|location| location.ends_with(self, suffix));
      if file.is_empty() {
         self.located(|location| location.is_under(self, suffix))
      } else {
         file
      }
   }

   #[must_use]
   pub fn module(&self, suffix: &str) -> Funcs<'_> {
      self.located(|location| location.ends_with(self, suffix) || location.is_under(self, suffix))
   }

   fn located(&self, wanted: impl Fn(&Location) -> bool) -> Funcs<'_> {
      let sites = self
         .locations()
         .filter(wanted)
         .flat_map(|location| {
            self
               .loads_of(location.file.slot..location.file.slot + 1)
               .into_iter()
               .map(|(site, _)| site)
         })
         .collect::<Vec<usize>>();
      self.funcs(sites)
   }

   #[must_use]
   pub fn tracing(&self, target: &str) -> Funcs<'_> {
      let width = self.image.pointer_width;
      let mut sites = Vec::new();
      for hit in self.text(target.as_bytes()) {
         for slot in self.strs_over(hit) {
            if slot.ptr != hit || slot.len != target.len() {
               continue;
            }
            let name = slot.slot.saturating_sub(2 * width);
            let opens = name.saturating_sub(6 * width)..name + 1;
            let back = |callsite: usize| {
               (0..6).any(|word| {
                  self
                     .image
                     .read_usize(callsite + word * width)
                     .is_some_and(|meta| opens.contains(&meta))
               })
            };
            for word in (name..name + 14 * width).step_by(width) {
               let Some(callsite) = self.image.read_usize(word).filter(|&at| back(at)) else {
                  continue;
               };
               sites.extend(
                  self
                     .loads_of(callsite..callsite + 1)
                     .into_iter()
                     .map(|(site, _)| site),
               );
            }
         }
      }
      self.funcs(sites)
   }
}

#[expect(
   clippy::needless_collect,
   reason = "every chunk spawns before the first join"
)]
fn immediates<'a>(code: &'a [u8], word: &'a [u8; 8]) -> impl Iterator<Item = usize> + 'a {
   memchr::memmem::find_iter(code, word)
      .filter(|&at| at >= 2 && matches!(code[at - 2..at], [0x48 | 0x49, 0xB8..=0xBF]))
}

fn across<T: Send>(
   functions: &[(usize, usize)],
   work: impl Fn(&[(usize, usize)]) -> T + Sync,
) -> Vec<T> {
   let threads = std::thread::available_parallelism().map_or(1, usize::from);
   if threads <= 1 {
      return vec![work(functions)];
   }
   let chunk = functions.len().div_ceil(threads).max(1);
   let work = &work;
   std::thread::scope(|scope| {
      let handles = functions
         .chunks(chunk)
         .map(|part| scope.spawn(move || work(part)))
         .collect::<Vec<_>>();
      handles
         .into_iter()
         .map(|handle| {
            handle
               .join()
               .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
         })
         .collect()
   })
}

#[derive(Clone, Copy, Debug)]
pub struct Location {
   pub file:   StrSlot,
   pub line:   u32,
   pub column: u32,
}

impl Location {
   fn ends_with(&self, ix: &Index<'_>, suffix: &str) -> bool {
      let file = ix.str_of(self.file).as_bytes();
      file.len() >= suffix.len() && same_path(&file[file.len() - suffix.len()..], suffix)
   }

   fn is_under(&self, ix: &Index<'_>, file: &str) -> bool {
      let Some(module) = file.strip_suffix(".rs") else {
         return false;
      };
      let folder = format!("{module}/");
      ix.str_of(self.file)
         .as_bytes()
         .windows(folder.len())
         .any(|part| same_path(part, &folder))
   }
}

fn same_path(have: &[u8], want: &str) -> bool {
   have.len() == want.len()
      && have
         .iter()
         .zip(want.as_bytes())
         .all(|(&have, &want)| have == want || (want == b'/' && have == b'\\'))
}

#[derive(Clone, Copy)]
pub struct Func<'ix> {
   ix:        &'ix Index<'ix>,
   pub start: usize,
   pub end:   usize,
}

impl std::fmt::Debug for Func<'_> {
   fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
      write!(f, "{:#x}", self.start)
   }
}

impl<'ix> Func<'ix> {
   #[must_use]
   pub const fn size(&self) -> usize {
      self.end - self.start
   }

   #[must_use]
   pub fn steps(&self) -> Vec<Step> {
      op::decode(self.ix.image, self.ix.isa, self.start, self.end)
   }

   #[must_use]
   pub fn head(&self, count: usize) -> Vec<Step> {
      op::decode_head(self.ix.image, self.ix.isa, self.start, self.end, count)
   }

   #[must_use]
   pub fn calls(&self) -> Vec<usize> {
      self
         .calls_at()
         .into_iter()
         .map(|(_, callee)| callee)
         .collect()
   }

   #[must_use]
   pub fn calls_at(&self) -> Vec<(usize, usize)> {
      self
         .steps()
         .iter()
         .filter_map(|step| {
            let callee = match step.op {
               Op::Call(target) => self.through_outlined(target),
               Op::Jump(target) if !(self.start..self.end).contains(&target) => Some(target),
               _ => None,
            }?;
            Some((step.at, callee))
         })
         .collect()
   }

   pub(crate) fn through_outlined(&self, target: usize) -> Option<usize> {
      self.ix.outlined(target, 6).map_or(Some(target), |stub| {
         match stub.last().map(|step| step.op) {
            Some(Op::Jump(tail)) => Some(tail),
            _ => None,
         }
      })
   }

   #[must_use]
   pub fn flat_steps(&self) -> Vec<Step> {
      const MOST: usize = 12;
      let mut flat = Vec::new();
      for step in self.steps() {
         let (target, called) = match step.op {
            Op::Call(target) => (target, true),
            Op::Jump(target) if !(self.start..self.end).contains(&target) => (target, false),
            _ => {
               flat.push(step);
               continue;
            },
         };
         let Some(mut stub) = self.ix.outlined(target, MOST) else {
            flat.push(step);
            continue;
         };
         if let Some(last) = stub.last_mut() {
            match last.op {
               Op::Jump(tail) if called => last.op = Op::Call(tail),
               Op::Ret if called => {
                  stub.pop();
               },
               _ if called && let Native::Arm64(Insn::Br { rn }) = last.native => {
                  last.native = Native::Arm64(Insn::Blr { rn });
               },
               _ => {},
            }
         }
         flat.extend(stub);
      }
      flat
   }

   #[must_use]
   pub fn loads(&self) -> Vec<usize> {
      self
         .steps()
         .iter()
         .filter_map(|step| {
            match step.op {
               Op::Addr { target, .. } | Op::Global { target, .. } => Some(target),
               _ => None,
            }
         })
         .collect()
   }

   #[must_use]
   pub fn callers(&self) -> Funcs<'ix> {
      self.ix.funcs(self.ix.call_sites(self.start))
   }

   #[must_use]
   pub fn flat_callers(&self) -> Funcs<'ix> {
      self.ix.funcs(self.flat_call_sites())
   }

   #[must_use]
   pub fn flat_call_sites(&self) -> Vec<usize> {
      self
         .ix
         .call_sites(self.start)
         .into_iter()
         .flat_map(|site| {
            let stub = self.ix.function(site).filter(|caller| {
               self.ix.outlined(caller.start, 12).is_some_and(|steps| {
                  steps.last().map(|step| step.op) == Some(Op::Jump(self.start))
               })
            });
            stub.map_or_else(|| vec![site], |stub| self.ix.call_sites(stub.start))
         })
         .collect()
   }

   #[must_use]
   pub fn next(&self) -> Option<Self> {
      let at = self
         .ix
         .functions
         .partition_point(|&(start, _)| start < self.end);
      let &(start, end) = self.ix.functions.get(at)?;
      Some(Self {
         ix: self.ix,
         start,
         end,
      })
   }

   pub fn call(&self, n: usize) -> Found<Self> {
      let callee = *self
         .calls()
         .get(n)
         .ok_or_else(|| format!("{self:?} makes no call {n}"))?;
      self.ix.func(callee)
   }
}

pub struct Funcs<'ix> {
   list: Vec<Func<'ix>>,
}

impl<'ix> Funcs<'ix> {
   #[must_use]
   pub fn filter(self, keep: impl Fn(&Func<'ix>) -> bool) -> Self {
      Self {
         list: self.list.into_iter().filter(|func| keep(func)).collect(),
      }
   }

   pub fn one(&self, what: &str) -> Found<Func<'ix>> {
      one(what, &self.list)
   }

   #[must_use]
   pub fn callers(&self) -> Self {
      let Some(first) = self.list.first() else {
         return Self { list: Vec::new() };
      };
      first.ix.funcs(
         self
            .list
            .iter()
            .flat_map(|func| first.ix.call_sites(func.start)),
      )
   }

   #[must_use]
   pub fn and(self, other: &Self) -> Self {
      self.filter(|func| other.list.iter().any(|them| them.start == func.start))
   }

   #[must_use]
   pub const fn len(&self) -> usize {
      self.list.len()
   }

   #[must_use]
   pub const fn is_empty(&self) -> bool {
      self.list.is_empty()
   }

   pub fn iter(&self) -> impl Iterator<Item = &Func<'ix>> {
      self.list.iter()
   }
}

impl<'ix> IntoIterator for Funcs<'ix> {
   type IntoIter = std::vec::IntoIter<Func<'ix>>;
   type Item = Func<'ix>;

   fn into_iter(self) -> Self::IntoIter {
      self.list.into_iter()
   }
}

fn borrows_frame(steps: &[Step]) -> bool {
   const CALLEE_SAVED: u32 = 0x1FF8_0000;
   let mut written = 0_u32;
   steps.iter().any(|step| {
      let base = match step.op {
         Op::Load { base, .. }
         | Op::Store { base, .. }
         | Op::LoadPair { base, .. }
         | Op::StorePair { base, .. }
         | Op::Offset { base, .. } => Some(base),
         _ => None,
      };
      let borrowed = base.is_some_and(|base| CALLEE_SAVED & !written & 1 << base != 0);
      written |= step.writes;
      borrowed
   })
}

#[cfg(test)]
mod share_tests {
   use std::borrow::Cow;

   use phoenix_hook::image::{
      Format,
      Image,
      Segment,
   };

   use super::*;

   fn image() -> Image<'static> {
      const BASE: usize = 0x1000;
      const TEXT: usize = BASE + 0x100;
      let mut data = Vec::new();
      data.extend_from_slice(&TEXT.to_le_bytes());
      data.extend_from_slice(&5usize.to_le_bytes());
      let mut text = vec![0xC3u8; 0x100];
      text.extend_from_slice(b"hello");
      Image {
         path:            "test".to_owned(),
         format:          Format::Elf,
         build_id:        None,
         segments:        vec![
            Segment {
               addr:       BASE,
               bytes:      Cow::Owned(text),
               executable: true,
               writable:   false,
            },
            Segment {
               addr:       0x4000,
               bytes:      Cow::Owned(data),
               executable: false,
               writable:   false,
            },
         ],
         eh_frame_hdr:    None,
         arm_exidx:       None,
         pdata:           None,
         pointer_width:   size_of::<usize>(),
         function_starts: None,
         data_hits:       phoenix_hook::image::DataHits::default(),
      }
   }

   #[test]
   fn an_index_rebuilt_from_its_parts_holds_the_same_tables() {
      let image = Box::leak(Box::new(image()));
      let index = Box::leak(Box::new(Index::new(image, Isa::HOST)));
      let shared = Box::leak(Box::new(index.share()));
      let copy = unsafe { Index::from_parts(image, Isa::HOST, shared.parts()) }.unwrap();
      assert_eq!(copy.strs().len(), 1);
      assert_eq!(copy.strs()[0].ptr, index.strs()[0].ptr);
      assert_eq!(copy.functions, index.functions);
      assert_eq!(copy.base, index.base);
   }
}
