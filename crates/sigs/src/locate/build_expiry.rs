use crate::{
   Found,
   index::{
      Func,
      Index,
      Isa,
      Op,
      Step,
      Value,
      flow::{
         self,
         Val,
      },
   },
   locate::x86_frame,
};

const EXPIRY: u64 = 14 * 86_400_000;
const NAG: u64 = 7 * 86_400_000;
const CHANNEL: [isize; 2] = [0x11, 0x12];
const OPENING: usize = 8;

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct BuildExpiry {
   pub state: usize,
   pub tail:  usize,
   pub len:   usize,
}

pub fn state(ix: &Index<'_>) -> Found<BuildExpiry> {
   let callees = |func: &Func<'_>| {
      func
         .calls()
         .into_iter()
         .filter_map(|callee| ix.function(callee).filter(|func| func.start == callee))
         .collect::<Vec<_>>()
   };
   let mut near = ix
      .source("build_expiry.rs")
      .iter()
      .flat_map(callees)
      .collect::<Vec<_>>();
   near.extend(near.iter().flat_map(callees).collect::<Vec<_>>());
   let beside = near
      .iter()
      .filter(|func| holds(&func.steps(), EXPIRY) && holds(&func.steps(), NAG))
      .flat_map(|func| func.callers().iter().flat_map(callees).collect::<Vec<_>>())
      .collect::<Vec<_>>();
   near.extend(beside);
   near.sort_unstable_by_key(|func| func.start);
   near.dedup_by_key(|func| func.start);
   let found = near
      .iter()
      .filter(|func| opens(&func.head(OPENING)))
      .filter_map(|func| expiry(ix, func))
      .collect::<Vec<_>>();
   crate::one("build expiry state", &found)
}

fn opens(head: &[Step]) -> bool {
   if head.iter().any(
      |step| matches!(step.op, Op::CmpMem { offset, size: 1, .. } if CHANNEL.contains(&offset)),
   ) {
      return true;
   }
   let Some(load) = head.iter().position(|step| {
      matches!(step.op, Op::Load { offset, size: 1, .. } if CHANNEL.contains(&offset))
   }) else {
      return false;
   };
   head[load..]
      .iter()
      .any(|step| matches!(step.op, Op::Cmp { .. }))
}

fn holds(steps: &[Step], want: u64) -> bool {
   steps.iter().any(|step| {
      match step.op {
         Op::Imm { value, .. } | Op::Cmp { value, .. } => value == want,
         Op::Offset { offset, .. } => u64::try_from(offset).is_ok_and(|offset| offset == want),
         _ => false,
      }
   })
}

fn expiry(ix: &Index<'_>, func: &Func<'_>) -> Option<BuildExpiry> {
   let steps = func.steps();
   if !holds(&steps, EXPIRY) || !holds(&steps, NAG) {
      return None;
   }
   let slot = ix.isa.slot()?;
   let mut tails = Vec::new();
   flow::walk(ix.isa, &steps, |at, step, regs| {
      let zero = match step.op {
         Op::Store {
            value,
            base,
            offset: 0,
            size: 4,
         } if base == slot => {
            match value {
               Value::Imm(value) => value == 0,
               Value::Reg(reg) => {
                  ix.isa.zero() == Some(reg) || regs[usize::from(reg)] == Val::Imm(0)
               },
            }
         },
         _ => false,
      };
      if zero {
         tails.push(at);
      }
   });
   let zero = ix.isa.zero();
   let frame = match ix.isa {
      Isa::X86_64 { .. } => x86_frame(ix, &steps),
      _ => 0,
   };
   let in_register = || {
      if frame > 0 {
         let site = steps[frame - 1].at + usize::from(steps[frame - 1].len);
         return steps.windows(3).find_map(|three| {
            (three[0].op == (Op::Imm { reg: 0, value: 0 })
               && ix.image.read(three[1].at, 1) == Some(&[0x5D][..])
               && three[2].op == Op::Ret)
               .then(|| {
                  let len = three.iter().map(|step| usize::from(step.len)).sum();
                  (Some(site), three[0].at, len)
               })
         });
      }
      steps.windows(2).find_map(|pair| {
         matches!((pair[0].op, pair[1].op), (Op::Imm { reg: 0, value: 0 }, Op::Ret))
            .then(|| (None, pair[0].at, usize::from(pair[0].len) + usize::from(pair[1].len)))
      })
   };
   let found = tails.into_iter().find_map(|at| tail(&steps, at, slot, zero)).or_else(in_register);
   found.map(|(site, tail, len)| {
      BuildExpiry {
         state: site.unwrap_or(func.start),
         tail,
         len,
      }
   })
}

fn tail(
   steps: &[Step],
   at: usize,
   slot: u8,
   zero: Option<u8>,
) -> Option<(Option<usize>, usize, usize)> {
   let straight = |head: &[Step]| {
      !head
         .iter()
         .any(|step| matches!(step.op, Op::Branch(_) | Op::Jump(_) | Op::Call(_) | Op::Ret))
   };
   let (site, start) = match (at.checked_sub(1).map(|before| steps[before].op), steps[at].op) {
      (_, Op::Store { value: Value::Imm(0), .. }) => (None, at),
      (_, Op::Store { value: Value::Reg(stored), .. }) if zero == Some(stored) => (None, at),
      (Some(Op::Imm { reg, value: 0 }), Op::Store { value: Value::Reg(stored), .. })
         if reg == stored =>
      {
         (None, at - 1)
      },
      (Some(Op::Branch(_)), Op::Store { .. }) if straight(&steps[..at - 1]) => {
         (Some(steps[at - 1].at), at)
      },
      _ => return None,
   };
   let after = steps.get(at + 1..)?;
   let ret = after.iter().position(|step| step.op == Op::Ret)?;
   let moves_slot = after[..ret]
      .iter()
      .all(|step| matches!(step.op, Op::Move { dst: 0, src } if src == slot));
   if ret > 1 || !moves_slot {
      return None;
   }
   let end = after[ret].at + usize::from(after[ret].len);
   Some((site, steps[start].at, end - steps[start].at))
}
