use std::{
   collections::{
      BTreeMap,
      HashMap,
   },
   fmt,
};

use phoenix_hook::arm64::Insn;

use crate::{
   Found,
   StaffSpot,
   index::{
      Body,
      CodeMap,
      Func,
      Isa,
      Line,
      Native,
      Op,
      Reg,
      flow::Val,
   },
   pick::Pick,
};

const NEAR: usize = 3;

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct Staff {
   pub field: StaffSpot,
}

impl fmt::Display for Staff {
   fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
      let StaffSpot { tag, value } = self.field;
      write!(out, "tag {tag:#x}, value {value:#x}")
   }
}

pub fn staff(ix: &CodeMap<'_>) -> Found<Staff> {
   let mut headers = HashMap::new();
   let mut readers = BTreeMap::<isize, Vec<Func<'_>>>::new();
   for func in ix.module("ops/experiments.rs") {
      for tag in guarded_pairs(ix, &func.body(), &mut headers) {
         readers.entry(tag).or_default().push(func);
      }
   }
   let most = readers.values().map(Vec::len).max().unwrap_or_default();
   let (tag, _) = readers
      .into_iter()
      .filter(|(_, funcs)| funcs.len() == most)
      .single("field pair that experiments.rs reads through a guard")?;
   let tag = usize::try_from(tag).map_err(|_| format!("the staff pair lies at {tag}"))?;
   Ok(Staff {
      field: StaffSpot {
         tag,
         value: tag + 8,
      },
   })
}

struct GuardedRead {
   at:   usize,
   base: Reg,
   disp: isize,
   lock: usize,
}

fn guarded_reads(ix: &CodeMap<'_>, body: &Body) -> Vec<GuardedRead> {
   let mut guards = HashMap::<isize, usize>::new();
   let mut reads = Vec::new();
   for line in body.lines() {
      match line.op() {
         Op::Call(lock) => {
            let locals = (0..32).filter(|&reg| reg != ix.isa.sp());
            guards.extend(locals.filter_map(|reg| {
               if let Val::Stack(slot) = line.reg(reg) {
                  Some((slot, lock))
               } else {
                  None
               }
            }));
         },
         Op::Load {
            base,
            disp,
            size: 4 | 8,
            ..
         }
         | Op::CmpMem { base, disp, .. } => {
            if let Val::Parked { slot, shift_by } = line.reg(base)
               && let Some(&lock) = guards.get(&slot)
            {
               reads.push(GuardedRead {
                  at: line.at,
                  base,
                  disp: shift_by + disp,
                  lock,
               });
            }
         },
         _ => {},
      }
   }
   reads
}

fn guarded_pairs(ix: &CodeMap<'_>, body: &Body, headers: &mut HashMap<usize, isize>) -> Vec<isize> {
   let reads = guarded_reads(ix, body);
   let mut tags = Vec::new();
   for tag in &reads {
      let has_value = reads.iter().any(|value| {
         value.base == tag.base && value.disp == tag.disp + 8 && reaches(body, tag.at, value.at)
      });
      if has_value {
         let header = headers
            .entry(tag.lock)
            .or_insert_with(|| lock_header(ix, tag.lock));
         tags.push(tag.disp - *header);
      }
   }
   tags.into_iter().filter(|&tag| tag > 0).settled()
}

const fn is_near(from: usize, to: usize) -> bool {
   from < to && to <= from + NEAR
}

fn reaches(body: &Body, tag: usize, value: usize) -> bool {
   if is_near(tag, value) {
      return true;
   }
   let Some((loaded, _)) = body.steps[tag].op.load() else {
      return false;
   };
   let lands = |line: Line<'_>| {
      match line.step.native {
         Native::Arm64(Insn::Cbz { rt, target, .. }) if rt == loaded => body.find(target),
         _ => None,
      }
   };
   body
      .after(tag)
      .take(NEAR)
      .filter_map(lands)
      .any(|at| at == value || is_near(at, value))
}

fn lock_header(ix: &CodeMap<'_>, lock: usize) -> isize {
   const X86_HEADER: isize = 0x10;
   let Ok(func) = ix.func(lock) else {
      return 0;
   };
   if ix.isa == Isa::Aarch64 {
      return 0;
   }
   let steps = func.steps();
   let is_locked = |reg: Reg| {
      steps
         .iter()
         .any(|step| step.op == Op::Atomic { base: reg, disp: 0 })
   };
   let hands_lock_on = steps
      .iter()
      .filter_map(|step| step.op.store())
      .any(|(value, place)| {
         (place.disp, place.size) == (0, 8)
            && matches!(value, crate::index::Value::Reg(reg) if is_locked(reg))
      });
   if hands_lock_on { X86_HEADER } else { 0 }
}
