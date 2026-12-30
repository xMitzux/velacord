use std::collections::{
   BTreeMap,
   BTreeSet,
   HashMap,
};

use crate::{
   Found,
   index::{
      CodeMap,
      Func,
      Op,
      Place,
      Reg,
      Step,
      flow,
   },
   pick::Pick,
};

pub const TAB_FOR_GIFS: u32 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PickerFrame {
   pub render: usize,
   pub trap:   usize,
   pub tab:    usize,
}

const TRAP: &[u8] = b"emoji-picker-trap";

pub fn picker_frame(ix: &CodeMap<'_>) -> Found<PickerFrame> {
   let fields = ix.literal(b"PickerGridSearch").starts();
   let is_field = |callee: &usize| fields.contains(callee);
   let frame = ix
      .literal(TRAP)
      .filter(|func| func.calls().iter().any(is_field))
      .one("frame of the picker")?;
   let steps = frame.steps();
   if !steps.iter().any(groups_tabs) {
      return Err("the tabs of the picker are numbered differently".to_owned());
   }
   Ok(PickerFrame {
      render: frame.start,
      trap:   trap(ix, &frame)?,
      tab:    tab(ix, &steps)?,
   })
}

fn trap(ix: &CodeMap<'_>, frame: &Func<'_>) -> Found<usize> {
   let calls = frame.calls_near();
   let named = ix.text_uses(TRAP).filter_map(|site| {
      let (_, callee) = calls.iter().find(|&&(at, _)| at > site)?;
      frame.holds(site).then_some(*callee)
   });
   named.agreed("box around the picker")
}

fn groups_tabs(step: &Step) -> bool {
   const FIRST_SIX: u64 = 0x3F;
   const KNOWN: u64 = 0b10_1101;
   const MOST: u64 = 1 << 12;
   let number = step.op.constant();
   number.is_some_and(|(_, tabs)| tabs < MOST && tabs & FIRST_SIX == KNOWN)
}

fn tab(ix: &CodeMap<'_>, steps: &[Step]) -> Found<usize> {
   const COMPARED: [u64; 3] = [1, TAB_FOR_GIFS as u64, 5];
   let mut read = HashMap::<Reg, usize>::new();
   let mut compared = BTreeMap::<usize, BTreeSet<u64>>::new();
   flow::follow(ix.isa, steps, ix.isa.takes_after_slot(0)?, |step, holds| {
      let field = |place: Place| place.field().filter(|_| holds(place.base));
      let tested = match step.op {
         Op::Cmp { reg, value } => read.get(&reg).map(|&at| (at, value)),
         op => {
            op.compares()
               .and_then(|(place, value)| Some((field(place)?, value)))
         },
      };
      if let Some((at, value)) = tested {
         compared.entry(at).or_default().insert(value);
      }
      read.retain(|&reg, _| step.keeps(ix.isa, reg));
      if let Some((reg, place)) = step.op.load()
         && let Some(at) = field(place)
      {
         read.insert(reg, at);
      }
   });
   let tabs = compared
      .into_iter()
      .filter(|(_, seen)| COMPARED.iter().all(|tab| seen.contains(tab)));
   tabs.map(|(at, _)| at).single("open tab of the picker")
}
