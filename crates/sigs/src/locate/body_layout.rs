use std::collections::BTreeSet;

use crate::{
   Found,
   index::{
      Func,
      Index,
      Op,
      Step,
      Value,
   },
   locate::{
      channel::ChannelSidebar,
      gpui_layout::StyleOffsets,
   },
};

const ROW: &[u8] = b"app-body-row";
const SHARED: usize = 0x10;
const SPILLED: u64 = 2;
const SPILL_REACH: usize = 4;

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct BodyLayout {
   pub func:     usize,
   pub shared:   usize,
   pub style:    usize,
   pub children: usize,
   pub count:    usize,
   pub room:     usize,
}

pub fn body_layout(
   ix: &Index<'_>,
   sidebar: &ChannelSidebar,
   style: &StyleOffsets,
) -> Found<BodyLayout> {
   let mut rows = ix
      .literal(ROW)
      .iter()
      .flat_map(Func::calls)
      .filter_map(|callee| ix.func(callee).ok())
      .filter(|func| func.calls().contains(&sidebar.rail))
      .map(|func| func.start)
      .collect::<Vec<_>>();
   rows.sort_unstable();
   rows.dedup();
   let func = crate::one("app body row", &rows)?;
   let mut callees = ix.func(func)?.calls();
   callees.sort_unstable();
   callees.dedup();
   let callees = callees
      .into_iter()
      .filter_map(|callee| ix.func(callee).ok())
      .collect::<Vec<_>>();
   let display = isize::try_from(SHARED + style.display).map_err(|err| err.to_string())?;
   let styles = callees
      .iter()
      .filter_map(|callee| styled(&callee.steps(), display))
      .collect::<BTreeSet<_>>();
   let node = crate::one("element style", &styles.into_iter().collect::<Vec<_>>())?;
   let lists = callees
      .iter()
      .flat_map(Func::calls)
      .filter_map(|callee| ix.func(callee).ok())
      .filter_map(|callee| pushed(ix, &callee.steps()))
      .collect::<BTreeSet<_>>();
   let (children, room) = crate::one("element children", &lists.into_iter().collect::<Vec<_>>())?;
   Ok(BodyLayout {
      func,
      shared: SHARED,
      style: node,
      children,
      count: children + 8,
      room,
   })
}

fn styled(steps: &[Step], display: isize) -> Option<usize> {
   let set = steps.iter().any(|step| {
      matches!(step.op, Op::Store { offset, size: 1, .. } if offset == display)
   });
   if !set {
      return None;
   }
   steps.iter().find_map(|step| {
      match step.op {
         Op::Load { offset, size: 8, .. } if (0x20..0x200).contains(&offset) => {
            usize::try_from(offset).ok()
         },
         _ => None,
      }
   })
}

fn pushed(ix: &Index<'_>, steps: &[Step]) -> Option<(usize, usize)> {
   let node = ix.isa.arg(0)?;
   let (at, held, room) = steps.iter().take(16).enumerate().find_map(|(at, step)| {
      match step.op {
         Op::Load { reg, base, offset, size: 8 } if base == node && offset >= 0x40 => Some((at, reg, offset)),
         _ => None,
      }
   })?;
   let spilled = steps[at + 1..].iter().take(SPILL_REACH).any(|step| {
      matches!(step.op, Op::Cmp { reg, value: SPILLED } if reg == held)
   });
   if !spilled {
      return None;
   }
   let start = room - 0x20;
   let reads = |want: isize| {
      steps.iter().any(|step| {
         matches!(step.op, Op::Load { offset, size: 8, .. } if offset == want)
            || matches!(step.op, Op::Offset { offset, .. } if offset == want)
      })
   };
   let grows = steps.iter().any(|step| {
      matches!(step.op, Op::Store { value: Value::Reg(_), size: 8, .. })
   });
   (grows && reads(start) && reads(start + 8) && reads(room)).then_some((
      usize::try_from(start).ok()?,
      usize::try_from(room).ok()?,
   ))
}
