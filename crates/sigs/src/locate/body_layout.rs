use std::collections::BTreeSet;

use crate::{
   Found,
   index::{
      CodeMap,
      Func,
      Op,
      Step,
      Value,
   },
   locate::{
      channel::ChannelColumn,
      gpui_layout::StylePlaces,
   },
};

const ROW: &[u8] = b"app-body-row";
const SHARED: usize = 0x10;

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
   ix: &CodeMap<'_>,
   sidebar: &ChannelColumn,
   style: &StylePlaces,
) -> Found<BodyLayout> {
   let mut rows = ix
      .literal(ROW)
      .iter()
      .flat_map(Func::calls)
      .filter_map(|callee| ix.func(callee).ok())
      .filter(|func| func.calls().contains(&sidebar.rail))
      .map(|func| func.start)
      .collect::<Vec<_>>();
   crate::distinct(&mut rows);
   let func = crate::one("row of the app's body", &rows)?;
   let mut callees = ix.func(func)?.calls();
   crate::distinct(&mut callees);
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
   let set = steps
      .iter()
      .any(|step| matches!(step.op, Op::Store { disp, size: 1, .. } if disp == display));
   if !set {
      return None;
   }
   steps.iter().find_map(|step| {
      match step.op {
         Op::Load { disp, size: 8, .. } if (0x20..0x200).contains(&disp) => {
            usize::try_from(disp).ok()
         },
         _ => None,
      }
   })
}

fn pushed(ix: &CodeMap<'_>, steps: &[Step]) -> Option<(usize, usize)> {
   const SPILL_REACH: usize = 4;
   const SPILLED: u64 = 2;
   let node = ix.isa.arg(0)?;
   let (at, held, room) = steps.iter().take(16).enumerate().find_map(|(at, step)| {
      match step.op {
         Op::Load {
            reg,
            base,
            disp,
            size: 8,
         } if base == node && disp >= 0x40 => Some((at, reg, disp)),
         _ => None,
      }
   })?;
   let spilled = steps[at + 1..]
      .iter()
      .take(SPILL_REACH)
      .any(|step| matches!(step.op, Op::Cmp { reg, value: SPILLED } if reg == held));
   if !spilled {
      return None;
   }
   let start = room - 0x20;
   let reads = |want: isize| {
      steps.iter().any(|step| {
         matches!(step.op, Op::Load { disp, size: 8, .. } if disp == want)
            || matches!(step.op, Op::Offset { disp, .. } if disp == want)
      })
   };
   let grows = steps.iter().any(|step| {
      matches!(step.op, Op::Store {
         value: Value::Reg(_),
         size: 8,
         ..
      })
   });
   (grows && reads(start) && reads(start + 8) && reads(room))
      .then_some((usize::try_from(start).ok()?, usize::try_from(room).ok()?))
}
