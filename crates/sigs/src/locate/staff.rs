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
   StaffField,
   index::{
      Body,
      Func,
      Index,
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
   pub field: StaffField,
   pub check: Option<usize>,
}

impl fmt::Display for Staff {
   fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
      let StaffField { tag, value } = self.field;
      write!(out, "tag {tag:#x}, value {value:#x}")?;
      if let Some(check) = self.check {
         write!(out, ", check {check:#x}")?;
      }
      Ok(())
   }
}

pub fn staff(ix: &Index<'_>) -> Found<Staff> {
   let mut headers = HashMap::new();
   let mut readers = BTreeMap::<isize, Vec<Func<'_>>>::new();
   for func in ix.module("ops/experiments.rs") {
      for tag in guarded_pairs(ix, &func.body(), &mut headers) {
         readers.entry(tag).or_default().push(func);
      }
   }
   let most = readers.values().map(Vec::len).max().unwrap_or_default();
   let (tag, readers) = readers
      .into_iter()
      .filter(|(_, funcs)| funcs.len() == most)
      .single("field pair that experiments.rs reads through a guard")?;
   let tag = usize::try_from(tag).map_err(|_| format!("the staff pair lies at {tag}"))?;
   let check = (ix.isa == Isa::Thumb2)
      .then(|| {
         let forced = readers.iter().filter(|func| tests_second_argument(func));
         forced.single("reader that tests its force argument first")
      })
      .transpose()?;
   Ok(Staff {
      field: StaffField {
         tag,
         value: tag + 8,
      },
      check: check.map(|func| func.start),
   })
}

struct GuardedRead {
   at:     usize,
   base:   Reg,
   offset: isize,
   lock:   usize,
}

fn guarded_reads(ix: &Index<'_>, body: &Body) -> Vec<GuardedRead> {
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
            offset,
            size: 4 | 8,
            ..
         }
         | Op::CmpMem { base, offset, .. } => {
            if let Val::Spilled { slot, bias } = line.reg(base)
               && let Some(&lock) = guards.get(&slot)
            {
               reads.push(GuardedRead {
                  at: line.at,
                  base,
                  offset: bias + offset,
                  lock,
               });
            }
         },
         _ => {},
      }
   }
   reads
}

fn guarded_pairs(ix: &Index<'_>, body: &Body, headers: &mut HashMap<usize, isize>) -> Vec<isize> {
   let reads = guarded_reads(ix, body);
   let mut tags = Vec::new();
   for tag in &reads {
      let has_value = reads.iter().any(|value| {
         value.base == tag.base && value.offset == tag.offset + 8 && reaches(body, tag.at, value.at)
      });
      if has_value {
         let header = headers
            .entry(tag.lock)
            .or_insert_with(|| lock_header(ix, tag.lock));
         tags.push(tag.offset - *header);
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

fn lock_header(ix: &Index<'_>, lock: usize) -> isize {
   const X86_HEADER: isize = 0x10;
   let Ok(func) = ix.func(lock) else {
      return 0;
   };
   if matches!(ix.isa, Isa::Aarch64 | Isa::Thumb2) {
      return 0;
   }
   let steps = func.steps();
   let is_locked = |reg: Reg| {
      steps.iter().any(|step| {
         step.op
            == Op::Atomic {
               base:   reg,
               offset: 0,
            }
      })
   };
   let hands_lock_on = steps
      .iter()
      .filter_map(|step| step.op.store())
      .any(|(value, place)| {
         (place.offset, place.size) == (0, 8)
            && matches!(value, crate::index::Value::Reg(reg) if is_locked(reg))
      });
   if hands_lock_on { X86_HEADER } else { 0 }
}

fn tests_second_argument(func: &Func<'_>) -> bool {
   const FORCE: u32 = 1;
   let steps = func.steps();
   let branch = steps.iter().find(|step| step.op.is_branch());
   branch.is_some_and(|step| {
      matches!(step.native, Native::Thumb(word) if word & 0xF500 == 0xB100 && word & 7 == FORCE)
   })
}
