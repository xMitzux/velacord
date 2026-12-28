use std::ops::Range;

use crate::{
   Found,
   index::{
      Body,
      Func,
      Index,
      Isa,
      Op,
      Reg,
      Step,
      Value,
   },
   pick::Pick,
};

const DAY: u64 = 86_400_000;
const LIMITS: [u64; 2] = [14 * DAY, 7 * DAY];
const POP_RBP: [u8; 1] = [0x5D];
const RETURNS_ZERO: Op = Op::Imm { reg: 0, value: 0 };

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct BuildExpiry {
   pub state: usize,
   pub tail:  usize,
   pub len:   usize,
}

struct Answer {
   entry: Option<usize>,
   code:  Range<usize>,
}

pub fn state(ix: &Index<'_>) -> Found<BuildExpiry> {
   let inside = |funcs: &[Func<'_>]| {
      let calls = funcs.iter().flat_map(Func::calls);
      calls.filter(|&callee| ix.func(callee).is_ok()).settled()
   };
   let listed = |starts: Vec<usize>| ix.funcs(starts).into_iter().collect::<Vec<_>>();

   let callees = listed(inside(
      &ix.source("build_expiry.rs").into_iter().collect::<Vec<_>>(),
   ));
   let mut near = [&callees[..], &listed(inside(&callees))].concat();
   let around = near
      .iter()
      .filter(|func| knows_limits(&func.steps()))
      .flat_map(Func::callers)
      .collect::<Vec<_>>();
   near.extend(listed(inside(&around)));

   ix.funcs(near.iter().map(|func| func.start))
      .into_iter()
      .filter(checks_channel_first)
      .filter_map(|func| expiry(ix, &func))
      .single("build expiry state")
}

fn knows_limits(steps: &[Step]) -> bool {
   let number = |step: &Step| {
      match step.op {
         Op::Imm { value, .. } | Op::Cmp { value, .. } => Some(value),
         Op::Offset { offset, .. } => u64::try_from(offset).ok(),
         _ => None,
      }
   };
   LIMITS.iter().all(|limit| {
      steps
         .iter()
         .filter_map(number)
         .any(|number| number == *limit)
   })
}

fn checks_channel_first(func: &Func<'_>) -> bool {
   const OPENING: usize = 8;
   let is_channel = |size: u8, offset: isize| size == 1 && matches!(offset, 0x11 | 0x12);
   let mut loaded = false;
   func.head(OPENING).iter().any(|step| {
      match step.op {
         Op::CmpMem { size, offset, .. } => is_channel(size, offset),
         Op::Cmp { .. } => loaded,
         Op::Load { size, offset, .. } => {
            loaded |= is_channel(size, offset);
            false
         },
         _ => false,
      }
   })
}

fn expiry(ix: &Index<'_>, func: &Func<'_>) -> Option<BuildExpiry> {
   let body = func.body();
   if !knows_limits(&body.steps) {
      return None;
   }
   let slot = ix.isa.slot()?;
   let answer = through_slot(ix.isa, &body, slot).or_else(|| in_register(ix, &body.steps))?;
   Some(BuildExpiry {
      state: answer.entry.unwrap_or(func.start),
      tail:  answer.code.start,
      len:   answer.code.len(),
   })
}

fn through_slot(isa: Isa, body: &Body, slot: Reg) -> Option<Answer> {
   let answers = body.lines().filter(|line| {
      line.op().store().is_some_and(|(value, place)| {
         (place.base, place.offset, place.size) == (slot, 0, 4) && line.number(value) == Some(0)
      })
   });
   let mut sites = answers.map(|line| line.at);
   sites.find_map(|at| slot_answer(isa, &body.steps, at, slot))
}

fn slot_answer(isa: Isa, steps: &[Step], at: usize, slot: Reg) -> Option<Answer> {
   let (stored, _) = steps[at].op.store()?;
   let (before, after) = (steps[..at].split_last(), &steps[at + 1..]);
   let (entry, start) = match (stored, before) {
      _ if isa.is_zero(stored) => (None, &steps[at]),
      (Value::Reg(reg), Some((zero, _))) if zero.op == (Op::Imm { reg, value: 0 }) => (None, zero),
      (_, Some((branch, straight)))
         if branch.op.is_branch() && !straight.iter().any(|step| leaves(step.op)) =>
      {
         (Some(branch.at), &steps[at])
      },
      _ => return None,
   };
   let hands_over = Op::Move {
      dst: isa.ret(),
      src: slot,
   };
   let ret = match after {
      [ret, ..] if ret.op == Op::Ret => ret,
      [moved, ret, ..] if moved.op == hands_over && ret.op == Op::Ret => ret,
      _ => return None,
   };
   Some(Answer {
      entry,
      code: start.at..ret.end(),
   })
}

const fn leaves(op: Op) -> bool {
   matches!(op, Op::Branch(_) | Op::Jump(_) | Op::Call(_) | Op::Ret)
}

fn in_register(ix: &Index<'_>, steps: &[Step]) -> Option<Answer> {
   let frame = steps.len() - ix.behind_frame(steps).len();
   let Some(opened) = frame.checked_sub(1) else {
      let pair = steps
         .windows(2)
         .find(|pair| pair[0].op == RETURNS_ZERO && pair[1].op == Op::Ret)?;
      return Some(Answer {
         entry: None,
         code:  pair[0].at..pair[1].end(),
      });
   };
   let three = steps.windows(3).find(|three| {
      three[0].op == RETURNS_ZERO
         && ix.bytes(three[1].at) == Some(POP_RBP)
         && three[2].op == Op::Ret
   })?;
   Some(Answer {
      entry: Some(steps[opened].end()),
      code:  three[0].at..three[2].end(),
   })
}
