use std::{
   borrow::Cow,
   marker::PhantomData,
   ops::Range,
   panic,
   thread,
};

use phoenix_hook::{
   image::FunctionTable,
   sorted,
};

use super::{
   Index,
   Isa,
   Op,
   StrSlot,
   op::{
      self,
      Detail,
   },
};
use crate::Found;

pub const PARTS_VERSION: u32 = 1;

pub(super) type Keys = Cow<'static, [u64]>;

#[derive(Default)]
pub(super) struct Tables {
   pub calls: Keys,
   pub addrs: Keys,
}

impl Tables {
   fn joined(tables: Vec<Self>) -> Self {
      let (calls, addrs) = tables
         .into_iter()
         .map(|table| (table.calls.into_owned(), table.addrs.into_owned()))
         .unzip();
      Self {
         calls: Cow::Owned(sorted::join(calls)),
         addrs: Cow::Owned(sorted::join(addrs)),
      }
   }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Code {
   Functions,
   Gaps,
}

type Spans = [(usize, usize)];

const fn halves(key: u64) -> [usize; 2] {
   let bytes = key.to_le_bytes();
   let (halves, _) = bytes.as_chunks();
   [
      u32::from_le_bytes(halves[0]) as usize,
      u32::from_le_bytes(halves[1]) as usize,
   ]
}

impl Index<'_> {
   fn key(&self, site: usize, target: usize) -> Option<u64> {
      let [site, target] = [site, target].map(|at| u32::try_from(at.checked_sub(self.base)?).ok());
      Some(u64::from(target?) << 32 | u64::from(site?))
   }

   pub(super) fn range(
      &self,
      keys: &[u64],
      targets: Range<usize>,
   ) -> impl Iterator<Item = (usize, usize)> {
      let before = |target: usize| {
         let target = target.saturating_sub(self.base) as u64;
         keys.partition_point(|key| key >> 32 < target)
      };
      let found = &keys[before(targets.start)..before(targets.end)];
      found.iter().map(|&key| {
         let [site, target] = halves(key);
         (self.base + site, self.base + target)
      })
   }

   fn references(&self, spans: &Spans, code: Code) -> Tables {
      let tables = across(spans, |spans| {
         let (mut calls, mut addrs) = (Vec::new(), Vec::new());
         let mut steps = Vec::new();
         for &(start, end) in spans {
            let detail = Detail::WithoutWrites;
            op::decode_into(
               self.image,
               self.isa,
               start..end,
               usize::MAX,
               detail,
               &mut steps,
            );
            for step in &steps {
               match step.op {
                  Op::Call(callee) => calls.extend(self.key(step.at, callee)),
                  _ if code == Code::Gaps => {},
                  Op::Jump(tail) if !(start..end).contains(&tail) => {
                     calls.extend(self.key(step.at, tail));
                  },
                  op => addrs.extend(op.names().and_then(|target| self.key(step.at, target))),
               }
            }
         }
         calls.sort_unstable();
         addrs.sort_unstable();
         Tables {
            calls: Cow::Owned(calls),
            addrs: Cow::Owned(addrs),
         }
      });
      Tables::joined(tables)
   }

   fn gaps(&self) -> Vec<(usize, usize)> {
      const PIECE: usize = 1 << 16;
      if self.isa != Isa::Aarch64 || !matches!(self.image.table, FunctionTable::Unwind(_)) {
         return Vec::new();
      }
      let pairs = self.functions.windows(2);
      let gaps = pairs.flat_map(|pair| {
         let (from, to) = (pair[0].1.next_multiple_of(4), pair[1].0);
         let pieces = (from..to).step_by(PIECE);
         pieces.map(move |at| (at, to.min(at + PIECE)))
      });
      gaps.collect()
   }

   pub(super) fn tabulate(&mut self) -> Tables {
      let known = self.references(&self.functions, Code::Functions);
      let hidden = self.references(&self.gaps(), Code::Gaps);
      let mut targets = Vec::new();
      for calls in [&known.calls, &hidden.calls] {
         let same = calls.chunk_by(|one, other| one >> 32 == other >> 32);
         targets.extend(same.map(|same| self.base + halves(same[0])[1]));
      }
      targets.sort_unstable();
      targets.dedup();
      let (mut leaves, mut splits) = (Vec::new(), Vec::new());
      let mut behind = 0;
      for target in targets {
         let next = self.functions[behind..].iter();
         behind += next.take_while(|&&(start, _)| start <= target).count();
         let last = self.functions[..behind].last();
         match last.filter(|&&(_, end)| target < end) {
            None if self.image.is_code(target) => leaves.push(target),
            Some(&(start, _)) if start != target && self.opens_thumb(target) => {
               splits.push(target);
            },
            _ => {},
         }
      }
      self.split(&splits);
      let unlisted = self.unlisted(&leaves);
      if unlisted.is_empty() {
         return known;
      }
      let more = self.references(&unlisted, Code::Functions);
      self.functions.extend(unlisted);
      self.functions.sort_unstable();
      Tables::joined(vec![known, more])
   }

   fn opens_thumb(&self, at: usize) -> bool {
      const PUSH: u8 = 0xB5;
      const PUSH_WIDE: [u8; 2] = [0x2D, 0xE9];
      const LINK: u8 = 0x40;
      if self.isa != Isa::Thumb2 {
         return false;
      }
      match self.image.read(at, 4) {
         Some(&[_, PUSH, ..]) => true,
         Some(&[first, second, _, regs]) => [first, second] == PUSH_WIDE && regs & LINK != 0,
         _ => false,
      }
   }

   fn split(&mut self, splits: &[usize]) {
      let mut starts = splits.iter().copied().peekable();
      if starts.peek().is_none() {
         return;
      }
      let functions = std::mem::take(&mut self.functions);
      for (mut start, end) in functions {
         while let Some(at) = starts.next_if(|&at| at < end) {
            self.functions.push((start, at));
            start = at;
         }
         self.functions.push((start, end));
      }
   }

   fn unlisted(&self, leaves: &[usize]) -> Vec<(usize, usize)> {
      let spans = leaves.iter().enumerate().filter_map(|(at, &start)| {
         let listed = self
            .functions
            .partition_point(|&(listed, _)| listed <= start);
         let listed = self.functions.get(listed).map(|&(listed, _)| listed);
         let mut segments = self.image.segments.iter();
         let segment = segments.find(|segment| segment.executable && segment.contains(start))?;
         let leaf = leaves.get(at + 1).copied();
         let ends = [listed, leaf, Some(segment.end())];
         let end = ends.into_iter().flatten().min()?;
         Some((start, end))
      });
      spans.collect()
   }
}

pub(super) fn across<T: Send>(spans: &Spans, work: impl Fn(&Spans) -> T + Sync) -> Vec<T> {
   let workers = thread::available_parallelism().map_or(1, usize::from);
   let share = spans.len().div_ceil(workers).max(1);
   let work = &work;
   thread::scope(|scope| {
      let mut shares = spans.chunks(share);
      let own = shares.next();
      let helpers = shares
         .map(|share| scope.spawn(move || work(share)))
         .collect::<Vec<_>>();
      let mut done = own.map(work).into_iter().collect::<Vec<_>>();
      for helper in helpers {
         done.push(
            helper
               .join()
               .unwrap_or_else(|err| panic::resume_unwind(err)),
         );
      }
      done
   })
}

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

pub(super) struct Lists {
   pub functions: Vec<(usize, usize)>,
   pub tables:    Tables,
   pub strs:      Cow<'static, [StrSlot]>,
}

impl Parts {
   pub(super) unsafe fn lists(&'static self, base: usize) -> Found<Lists> {
      const unsafe fn list<T>(start: *const T, len: usize) -> &'static [T] {
         if start.is_null() || len == 0 {
            &[]
         } else {
            unsafe { std::slice::from_raw_parts(start, len) }
         }
      }
      if self.version != PARTS_VERSION {
         return Err(format!(
            "index version {} instead of {PARTS_VERSION}",
            self.version
         ));
      }
      if self.base != base {
         return Err(format!(
            "the index is for an image at {:#x}, this one is at {base:#x}",
            self.base
         ));
      }
      let functions = unsafe { list(self.functions, self.functions_len) };
      Ok(Lists {
         functions: functions
            .iter()
            .copied()
            .map(<(usize, usize)>::from)
            .collect(),
         tables:    Tables {
            calls: Cow::Borrowed(unsafe { list(self.calls, self.calls_len) }),
            addrs: Cow::Borrowed(unsafe { list(self.addrs, self.addrs_len) }),
         },
         strs:      Cow::Borrowed(unsafe { list(self.strs, self.strs_len) }),
      })
   }
}

pub struct Shared<'ix> {
   parts:      Parts,
   _functions: Vec<[usize; 2]>,
   _index:     PhantomData<&'ix ()>,
}

impl<'ix> Shared<'ix> {
   pub(super) fn new(index: &'ix Index<'_>) -> Self {
      let functions = index.functions.iter().copied();
      let functions = functions.map(<[usize; 2]>::from).collect::<Vec<_>>();
      let (Tables { calls, addrs }, strs) = (index.tables(), index.strs());
      Self {
         parts:      Parts {
            version:       PARTS_VERSION,
            base:          index.base,
            functions:     functions.as_ptr(),
            functions_len: functions.len(),
            calls:         calls.as_ptr(),
            calls_len:     calls.len(),
            addrs:         addrs.as_ptr(),
            addrs_len:     addrs.len(),
            strs:          strs.as_ptr(),
            strs_len:      strs.len(),
         },
         _functions: functions,
         _index:     PhantomData,
      }
   }

   #[must_use]
   pub const fn parts(&self) -> &Parts {
      &self.parts
   }
}
