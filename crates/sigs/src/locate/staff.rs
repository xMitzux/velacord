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
      Func,
      Index,
      Isa,
      Native,
      Op,
      Reg,
      Step,
      Value,
      flow::{
         self,
         Val,
      },
   },
};

const LOCK_DATA: isize = 0x10;

const PAIR_REACH: usize = 3;

#[derive(Clone, Copy)]
struct Read {
   step:   usize,
   base:   Reg,
   offset: isize,
   lock:   usize,
}

fn reads(ix: &Index<'_>, steps: &[Step]) -> Vec<Read> {
   let sp = usize::from(ix.isa.sp());
   let mut filled = HashMap::<isize, usize>::new();
   let mut out = Vec::new();
   flow::walk(ix.isa, steps, |step, at, regs| {
      let mut read = |base: Reg, offset: isize| {
         if let Val::Spilled { slot, bias } = regs[usize::from(base)]
            && let Some(&lock) = filled.get(&slot)
         {
            out.push(Read {
               step,
               base,
               offset: bias + offset,
               lock,
            });
         }
      };
      match at.op {
         Op::Load {
            base,
            offset,
            size: 4 | 8,
            ..
         }
         | Op::CmpMem { base, offset, .. } => read(base, offset),
         Op::Call(callee) => {
            for (reg, val) in regs.iter().enumerate() {
               if let Val::Stack(slot) = *val
                  && reg != sp
               {
                  filled.insert(slot, callee);
               }
            }
         },
         _ => {},
      }
   });
   out
}

fn points_at_lock(ix: &Index<'_>, lock: usize) -> bool {
   let Ok(func) = ix.func(lock) else {
      return false;
   };
   let steps = func.steps();
   let atomics = steps
      .iter()
      .filter_map(|step| {
         match step.op {
            Op::Atomic { base, offset: 0 } => Some(base),
            _ => None,
         }
      })
      .collect::<Vec<Reg>>();
   steps.iter().any(|step| {
      matches!(step.op,
         Op::Store { value: Value::Reg(value), offset: 0, size: 8, .. } if atomics.contains(&value))
   })
}

fn pairs(
   ix: &Index<'_>,
   steps: &[Step],
   reads: &[Read],
   headers: &mut HashMap<usize, isize>,
) -> Vec<isize> {
   let x86 = !matches!(ix.isa, Isa::Aarch64 | Isa::Thumb2);
   let index_of = steps
      .iter()
      .enumerate()
      .map(|(index, step)| (step.at, index))
      .collect::<HashMap<usize, usize>>();
   let near = |from: usize, to: usize| to > from && to - from <= PAIR_REACH;
   let follows = |tag: usize, value: usize| {
      let Op::Load { reg, .. } = steps[tag].op else {
         return near(tag, value);
      };
      near(tag, value)
         || steps.iter().skip(tag + 1).take(PAIR_REACH).any(|step| {
            matches!(step.native, Native::Arm64(Insn::Cbz { rt, target, .. })
               if rt == reg
                  && index_of.get(&target).is_some_and(|&to| to == value || near(to, value)))
         })
   };
   let mut tags = reads
      .iter()
      .flat_map(|tag| {
         reads
            .iter()
            .filter(|value| {
               value.base == tag.base
                  && value.offset == tag.offset + 8
                  && follows(tag.step, value.step)
            })
            .map(|_| *tag)
      })
      .map(|tag| {
         let header = *headers.entry(tag.lock).or_insert_with(|| {
            if x86 && points_at_lock(ix, tag.lock) {
               LOCK_DATA
            } else {
               0
            }
         });
         tag.offset - header
      })
      .filter(|&tag| tag > 0)
      .collect::<Vec<isize>>();
   tags.sort_unstable();
   tags.dedup();
   tags
}

fn thumb_check(ix: &Index<'_>, readers: &[Func<'_>]) -> Option<usize> {
   let force = ix.isa.arg(1)?;
   let tests_force = |func: &Func<'_>| {
      func
         .steps()
         .iter()
         .find(|step| matches!(step.op, Op::Branch(_)))
         .is_some_and(|step| {
            matches!(step.native, Native::Thumb(hw)
               if hw & 0xF500 == 0xB100 && (hw & 7) as Reg == force)
         })
   };
   let checks = readers
      .iter()
      .filter(|func| tests_force(func))
      .map(|func| func.start)
      .collect::<Vec<usize>>();
   match checks[..] {
      [only] => Some(only),
      _ => None,
   }
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct Staff {
   pub field: StaffField,
   pub check: Option<usize>,
}

impl fmt::Display for Staff {
   fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
      write!(
         out,
         "tag {:#x}, value {:#x}",
         self.field.tag, self.field.value
      )?;
      self
         .check
         .map_or(Ok(()), |check| write!(out, ", check {check:#x}"))
   }
}

pub fn staff(ix: &Index<'_>) -> Found<Staff> {
   let mut headers = HashMap::new();
   let mut votes = BTreeMap::<isize, Vec<Func<'_>>>::new();
   for func in ix.module("ops/experiments.rs") {
      let steps = func.steps();
      for tag in pairs(ix, &steps, &reads(ix, &steps), &mut headers) {
         votes.entry(tag).or_default().push(func);
      }
   }
   let mut ranked = votes.into_iter().collect::<Vec<(isize, Vec<Func<'_>>)>>();
   ranked.sort_by_key(|(_, readers)| std::cmp::Reverse(readers.len()));
   let [(tag, readers), rest @ ..] = &ranked[..] else {
      return Err("no experiments.rs reader takes a field pair through a guard".to_owned());
   };
   if let Some((other, _)) = rest.first().filter(|(_, next)| next.len() == readers.len()) {
      return Err(format!(
         "staff pair ties at {} readers between {tag:#x} and {other:#x}",
         readers.len()
      ));
   }
   let tag = usize::try_from(*tag).map_err(|_| "negative staff offset")?;
   let check = if ix.isa == Isa::Thumb2 {
      Some(thumb_check(ix, readers).ok_or("no reader tests its force argument first")?)
   } else {
      None
   };
   Ok(Staff {
      field: StaffField {
         tag,
         value: tag + 8,
      },
      check,
   })
}
