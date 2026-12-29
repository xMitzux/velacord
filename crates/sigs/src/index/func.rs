use std::fmt;

use phoenix_hook::arm64::Insn;

use super::{
   CodeMap,
   Native,
   Op,
   Step,
   op,
};
use crate::{
   Found,
   pick::Pick,
};

#[derive(Clone, Copy)]
pub struct Func<'ix> {
   pub(super) ix: &'ix CodeMap<'ix>,
   pub start:     usize,
   pub end:       usize,
}

impl fmt::Debug for Func<'_> {
   fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
      write!(out, "{:#x}", self.start)
   }
}

impl<'ix> Func<'ix> {
   #[must_use]
   pub const fn size(&self) -> usize {
      self.end - self.start
   }

   #[must_use]
   pub const fn holds(&self, address: usize) -> bool {
      self.start <= address && address < self.end
   }

   #[must_use]
   pub fn steps(&self) -> Vec<Step> {
      self.head(usize::MAX)
   }

   #[must_use]
   pub fn head(&self, count: usize) -> Vec<Step> {
      op::decode_head(self.ix.image, self.ix.isa, self.start, self.end, count)
   }

   const fn leaves_to(&self, op: Op) -> Option<usize> {
      match op {
         Op::Jump(target) if self.holds(target) => None,
         _ => op.goes_to(),
      }
   }

   #[must_use]
   pub fn flat_steps(&self) -> Vec<Step> {
      let mut flat = Vec::new();
      for step in self.steps() {
         let stub = self.leaves_to(step.op);
         let Some(stub) = stub.and_then(|target| self.ix.stub(target)) else {
            flat.push(step);
            continue;
         };
         flat.extend(stub);
         if step.op.callee().is_some() {
            returns_here(&mut flat);
         }
      }
      flat
   }

   #[must_use]
   pub fn calls_at(&self) -> Vec<(usize, usize)> {
      let steps = self.steps().into_iter();
      let calls = steps.filter_map(|step| {
         let target = self.leaves_to(step.op)?;
         let callee = match step.op {
            Op::Call(_) => self.through_outlined(target)?,
            _ => target,
         };
         Some((step.at, callee))
      });
      calls.collect()
   }

   #[must_use]
   pub fn calls(&self) -> Vec<usize> {
      let calls = self.calls_at().into_iter();
      calls.map(|(_, callee)| callee).collect()
   }

   pub fn call(&self, place: usize) -> Found<Self> {
      let callee = self.calls().get(place).copied();
      let callee =
         callee.ok_or_else(|| format!("{self:?} calls fewer than {} functions", place + 1));
      self.ix.func(callee?)
   }

   pub(crate) fn through_outlined(&self, target: usize) -> Option<usize> {
      const SHORT: usize = 6;
      let Some(stub) = self.ix.outlined(target, SHORT) else {
         return Some(target);
      };
      match stub.last()?.op {
         Op::Jump(tail) => Some(tail),
         _ => None,
      }
   }

   #[must_use]
   pub fn loads(&self) -> Vec<usize> {
      let steps = self.steps().into_iter();
      steps.filter_map(|step| step.op.names()).collect()
   }

   #[must_use]
   pub fn callers(&self) -> FuncList<'ix> {
      self.ix.funcs(self.ix.call_sites(self.start))
   }

   #[must_use]
   pub fn flat_callers(&self) -> FuncList<'ix> {
      self.ix.funcs(self.flat_call_sites())
   }

   #[must_use]
   pub fn flat_call_sites(&self) -> Vec<usize> {
      let sites = self.ix.call_sites(self.start).into_iter();
      let flat = sites.flat_map(|site| {
         let caller = self.ix.function(site).map(|caller| caller.start);
         let hops = |caller: &usize| {
            let stub = self.ix.stub(*caller);
            let last = stub.and_then(|stub| stub.last().copied());
            last.is_some_and(|last| last.op == Op::Jump(self.start))
         };
         let through = caller.filter(hops).map(|stub| self.ix.call_sites(stub));
         through.unwrap_or_else(|| vec![site])
      });
      flat.collect()
   }

   #[must_use]
   pub fn next(&self) -> Option<Self> {
      let functions = &self.ix.functions;
      let next = functions.partition_point(|&(start, _)| start < self.end);
      let &(start, end) = functions.get(next)?;
      Some(Self {
         start,
         end,
         ..*self
      })
   }
}

fn returns_here(stub: &mut Vec<Step>) {
   let Some(last) = stub.last_mut() else {
      return;
   };
   match (last.op, last.native) {
      (Op::Jump(tail), _) => last.op = Op::Call(tail),
      (_, Native::Arm64(Insn::Br { rn })) => last.native = Native::Arm64(Insn::Blr { rn }),
      (Op::Ret, _) => {
         stub.pop();
      },
      _ => {},
   }
}

pub struct FuncList<'ix> {
   list: Vec<Func<'ix>>,
}

impl<'ix> FuncList<'ix> {
   pub(super) fn new(mut list: Vec<Func<'ix>>) -> Self {
      list.sort_unstable_by_key(|func| func.start);
      list.dedup_by_key(|func| func.start);
      Self { list }
   }

   pub fn iter(&self) -> impl Iterator<Item = &Func<'ix>> {
      self.list.iter()
   }

   #[must_use]
   pub const fn len(&self) -> usize {
      self.list.len()
   }

   #[must_use]
   pub const fn is_empty(&self) -> bool {
      self.len() == 0
   }

   #[must_use]
   pub fn starts(&self) -> Vec<usize> {
      self.iter().map(|func| func.start).collect()
   }

   #[must_use]
   pub fn starts_with(&self, start: usize) -> bool {
      let found = self.list.binary_search_by_key(&start, |func| func.start);
      found.is_ok()
   }

   #[must_use]
   pub fn filter(mut self, keep: impl Fn(&Func<'ix>) -> bool) -> Self {
      self.list.retain(keep);
      self
   }

   #[must_use]
   pub fn and(self, other: &Self) -> Self {
      self.filter(|func| other.starts_with(func.start))
   }

   #[must_use]
   pub fn callers(&self) -> Self {
      let callers = self.iter().flat_map(|func| func.callers().list);
      Self::new(callers.collect())
   }

   pub fn one(&self, what: &str) -> Found<Func<'ix>> {
      self.iter().copied().single(what)
   }
}

impl<'ix> IntoIterator for FuncList<'ix> {
   type Item = Func<'ix>;
   type IntoIter = std::vec::IntoIter<Func<'ix>>;

   fn into_iter(self) -> Self::IntoIter {
      self.list.into_iter()
   }
}
