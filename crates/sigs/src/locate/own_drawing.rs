use std::collections::{
   BTreeMap,
   BTreeSet,
};

use crate::{
   Found,
   index::{
      CodeMap,
      Func,
      Isa,
      Op,
      Step,
      Value,
      flow,
   },
};

const DEEPEST: usize = 6;
const FEWEST_KINDS: usize = 8;
const MOST_KINDS: u64 = 32;
const JUST_BEFORE: usize = 24;
const NEWEST_WRITE: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct OwnDrawing {
   pub size: usize,
   pub kind: u32,
}

pub fn own_drawing(ix: &CodeMap<'_>, drawn: usize, child_node: usize) -> Found<OwnDrawing> {
   if ix.isa == Isa::Aarch64 {
      return Err("this isn't looked up on arm64 so far".to_owned());
   }
   let size = written(ix, &ix.func(drawn)?)?;
   let mut seen = BTreeSet::from([child_node]);
   let mut layer = vec![child_node];
   let mut found = BTreeSet::new();
   for _ in 0..DEEPEST {
      let mut next = Vec::new();
      for func in layer.into_iter().filter_map(|start| ix.function(start)) {
         let steps = func.plain_steps();
         let kinds = kinds(&steps);
         if kinds.len() >= FEWEST_KINDS {
            let fits = |held: usize| (size - NEWEST_WRITE..=size).contains(&held);
            found.extend(
               kinds
                  .into_iter()
                  .filter(|&(_, held)| held.is_some_and(fits))
                  .map(|(kind, _)| kind),
            );
         }
         next.extend(
            steps
               .iter()
               .filter_map(|step| {
                  match step.op {
                     Op::Call(to) => Some(to),
                     Op::Jump(to) => {
                        ix.function(to)
                           .map(|func| func.start)
                           .filter(|&start| start == to)
                     },
                     _ => None,
                  }
               })
               .filter(|callee| seen.insert(*callee)),
         );
      }
      layer = next;
   }
   let kind = crate::only(
      found.into_iter().collect::<Vec<_>>(),
      "kind of an own drawing",
   )?;
   Ok(OwnDrawing { size, kind })
}

fn end(disp: isize, size: u8) -> Option<usize> {
   usize::try_from(disp)
      .ok()
      .map(|disp| disp + usize::from(size))
}

fn written(ix: &CodeMap<'_>, func: &Func<'_>) -> Found<usize> {
   let out = ix
      .isa
      .arg(0)
      .ok_or("the first argument isn't in a register")?;
   let mut last = None;
   flow::follow(ix.isa, &func.steps(), out, |step, holds| {
      if let Op::Store {
         base, disp, size, ..
      }
      | Op::VecStore {
         base, disp, size, ..
      } = step.op
         && holds(base)
      {
         last = last.max(end(disp, size));
      }
   });
   last
      .filter(|&size| size > NEWEST_WRITE && size.is_multiple_of(align_of::<u64>()))
      .ok_or_else(|| "the own drawing has no size".to_owned())
}

fn kinds(steps: &[Step]) -> BTreeMap<u32, Option<usize>> {
   let mut found = BTreeMap::new();
   for (at, step) in steps.iter().enumerate() {
      let Op::Store {
         value: Value::Imm(kind),
         base: out,
         disp: 0,
         size: 4,
      } = step.op
      else {
         continue;
      };
      let Some(kind) = Some(kind)
         .filter(|&kind| kind < MOST_KINDS)
         .and_then(|kind| u32::try_from(kind).ok())
      else {
         continue;
      };
      let before = &steps[at.saturating_sub(JUST_BEFORE)..at];
      let boxed = before.iter().rev().take(2).find_map(|step| {
         match step.op {
            Op::Store {
               value: Value::Reg(boxed),
               base,
               disp: 8,
               size: 8,
            } if base == out => Some(boxed),
            _ => None,
         }
      });
      let held = boxed.and_then(|boxed| {
         before
            .iter()
            .filter_map(|step| {
               match step.op {
                  Op::Store {
                     base, disp, size, ..
                  }
                  | Op::VecStore {
                     base, disp, size, ..
                  } if base == boxed => end(disp, size),
                  _ => None,
               }
            })
            .max()
      });
      found.insert(kind, held);
   }
   found
}
