use std::collections::HashMap;

use iced_x86::{
   FlowControl,
   OpKind,
   Register,
};
use phoenix_hook::image::Format;
use serde::{
   Deserialize,
   Serialize,
};

use crate::{
   Found,
   index::{
      Func,
      Index,
      Isa,
      Op,
      Reg,
      RegSet,
      Step,
      Value,
      flow,
   },
   locate::mana_theme::scene_draw,
   pick::Pick,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowFrames {
   pub damage_switch: usize,
   pub present:       usize,
   pub needs_present: usize,
}

const CELL_VALUE: isize = 16;

pub fn window_frames(ix: &Index<'_>) -> Found<WindowFrames> {
   match (ix.isa, ix.image.format) {
      (Isa::X86_64 { .. }, Format::MachO) => {
         return Err("window frames are located on Windows and Linux only".to_owned());
      },
      (Isa::X86_64 { .. }, _) => {},
      _ => return Err("window frames are located on x86-64 only".to_owned()),
   }
   let draw = ix.func(scene_draw(ix)?.draw)?;
   let (present, needs_present) = presenter(ix, draw)?;
   Ok(WindowFrames {
      damage_switch: damage_switch(ix)?,
      present,
      needs_present,
   })
}

fn damage_switch(ix: &Index<'_>) -> Found<usize> {
   let readers = ix.literal(b"DISCORD_GPUI_DAMAGE");
   let steps = readers.one("damage switch reader")?.steps();
   let globals = || {
      steps.iter().filter_map(|step| {
         match step.op {
            Op::Global { target, store } => Some((step, target, store)),
            _ => None,
         }
      })
   };
   let read = globals().filter(|&(_, _, store)| !store);
   let switch = read.map(|(_, target, _)| target).agreed("damage switch")?;
   let mut uses = globals().filter(|&(_, target, _)| target == switch);
   let is_byte = |step| {
      ix.x86(step)
         .is_some_and(|insn| insn.memory_size().size() == 1)
   };
   if !uses.all(|(step, ..)| is_byte(step)) {
      return Err(format!(
         "the damage switch at {switch:#x} isn't accessed as a byte"
      ));
   }
   Ok(switch)
}

fn presenter(ix: &Index<'_>, draw: Func<'_>) -> Found<(usize, usize)> {
   const LEVELS: usize = 4;
   const HEAD: usize = 128;
   let levels = std::iter::successors(Some(draw.callers()), |level| Some(level.callers()));
   let methods = levels.take(LEVELS).flat_map(|level| level.starts());
   let entries = methods.flat_map(|method| ix.image.pointers_to(method));
   let slots = entries
      .filter_map(|entry| slot_in_vtable(ix, entry))
      .settled();
   if slots.is_empty() {
      return Err("no vtable holds a method that reaches the renderer draw".to_owned());
   }
   let calls_slot = |step: &Step| called_slot(ix, step).is_some_and(|slot| slots.contains(&slot));
   let candidates = ix.heads(HEAD, |head| {
      head.iter().any(|step| cleared_flag(step).is_some()) && head.iter().any(calls_slot)
   });
   let presents = candidates.iter().filter_map(|func| {
      let cell = cleared_cell(&func.steps(), &slots, ix.isa, |step| called_slot(ix, step));
      Some((func.start, cell?))
   });
   presents.single("Window::present")
}

fn slot_in_vtable(ix: &Index<'_>, entry: usize) -> Option<isize> {
   const WORDS: usize = 256;
   const HEADER: usize = 16;
   const LARGEST_ALIGN: usize = 64;
   const LARGEST: usize = 1 << 20;
   let mapped = |word: usize| {
      ix.image
         .segments
         .iter()
         .any(|segment| segment.contains(word))
   };
   for back in 1..WORDS {
      let at = entry.checked_sub(back * 8)?;
      let word = ix.image.read_usize(at)?;
      if word.is_power_of_two() && word <= LARGEST_ALIGN {
         let start = at.checked_sub(HEADER)?;
         let table = ix.vtable(start)?;
         let is_table = table.size < LARGEST && ix.image.is_code(table.drop);
         return is_table.then(|| isize::try_from(entry - start).ok())?;
      }
      if word != 0 && !mapped(word) {
         return None;
      }
   }
   None
}

fn loaded_slot(step: &Step) -> Option<isize> {
   let (_, place) = step.op.load()?;
   (place.size == 8).then_some(place.offset)
}

fn called_slot(ix: &Index<'_>, step: &Step) -> Option<isize> {
   loaded_slot(step).or_else(|| {
      if step.op != Op::Other || !flow::calls(step) {
         return None;
      }
      let call = ix.x86(step)?;
      let through_field = call.flow_control() == FlowControl::IndirectCall
         && call.op0_kind() == OpKind::Memory
         && ![Register::None, Register::RIP].contains(&call.memory_base())
         && call.memory_index() == Register::None;
      let slot = through_field.then(|| call.memory_displacement64().cast_signed())?;
      isize::try_from(slot).ok()
   })
}

fn cleared_flag(step: &Step) -> Option<Reg> {
   let (value, place) = step.op.store()?;
   let clears = value == Value::Imm(0) && place.offset == CELL_VALUE && place.size == 1;
   clears.then_some(place.base)
}

fn cleared_cell(
   steps: &[Step],
   slots: &[isize],
   isa: Isa,
   slot_of: impl Fn(&Step) -> Option<isize>,
) -> Option<usize> {
   let second = isa.arg(1)?;
   let mut this = RegSet::of(isa.arg(0)?);
   let mut cells = HashMap::<Reg, isize>::new();
   let mut method = None::<Reg>;
   let (mut passes_field, mut drawn) = (false, false);
   for step in steps {
      let slot = slot_of(step).is_some_and(|slot| slots.contains(&slot));
      drawn |= flow::calls(step) && passes_field && (slot || method.is_some());
      let cell = cleared_flag(step).filter(|_| drawn);
      if let Some(cell) = cell.and_then(|base| cells.get(&base)) {
         return usize::try_from(*cell).ok();
      }
      cells.retain(|&reg, _| step.keeps(isa, reg));
      method = method.filter(|&reg| step.keeps(isa, reg));
      passes_field &= step.keeps(isa, second);
      match step.op {
         Op::Offset { reg, base, .. } => passes_field |= reg == second && this.has(base),
         Op::Load {
            reg,
            base,
            offset,
            size,
         } => {
            method = if slot { Some(reg) } else { method };
            if drawn && size == 8 && this.has(base) {
               cells.insert(reg, offset);
            }
         },
         _ => {},
      }
      this.pass(isa, step);
   }
   None
}

#[cfg(test)]
mod tests {
   use super::*;
   use crate::index::Native;

   const WINDOWS: Isa = Isa::X86_64 { win64: true };
   const RAX: Reg = 0;
   const THIS: Reg = 1;
   const SECOND: Reg = 2;
   const SAVED: Reg = 3;
   const CELL: Reg = 6;
   const RENDERER: Reg = 8;
   const PRESENT: isize = 0x28;
   const NEEDS_PRESENT: isize = 0x2F0;

   fn step(op: Op) -> Step {
      let (writes, native) = match op {
         Op::Move { dst: reg, .. } | Op::Offset { reg, .. } | Op::Load { reg, .. } => {
            (1 << reg, iced_x86::Mnemonic::Mov)
         },
         Op::Other => (1 << RAX, iced_x86::Mnemonic::Call),
         _ => (0, iced_x86::Mnemonic::Mov),
      };
      Step {
         at: 0,
         len: 1,
         op,
         writeback: None,
         writes,
         native: Native::X86(native),
      }
   }

   fn word(reg: Reg, base: Reg, offset: isize) -> Op {
      Op::Load {
         reg,
         base,
         offset,
         size: 8,
      }
   }

   fn draws_then_clears(called: &[Op], slot: isize) -> Option<usize> {
      let begins = [
         Op::Move {
            dst: SAVED,
            src: THIS,
         },
         Op::Offset {
            reg:    SECOND,
            base:   SAVED,
            offset: 0x100,
         },
         word(RAX, RENDERER, PRESENT),
      ];
      let ends = [word(CELL, SAVED, NEEDS_PRESENT), Op::Store {
         value:  Value::Imm(0),
         base:   CELL,
         offset: CELL_VALUE,
         size:   1,
      }];
      let ops = begins.iter().chain(called).chain(&ends);
      let steps = ops.map(|&op| step(op)).collect::<Vec<_>>();
      cleared_cell(&steps, &[slot], WINDOWS, loaded_slot)
   }

   #[test]
   fn the_cell_is_the_one_cleared_after_the_draw_call() {
      let cell = NEEDS_PRESENT.cast_unsigned();
      assert_eq!(draws_then_clears(&[Op::Other], PRESENT), Some(cell));
      assert_eq!(draws_then_clears(&[Op::Other], PRESENT + 8), None);
   }

   #[test]
   fn without_a_draw_call_that_gets_the_field_there_is_no_cell() {
      let overwritten = [word(SECOND, RENDERER, 0), Op::Other];
      assert_eq!(draws_then_clears(&[], PRESENT), None);
      assert_eq!(draws_then_clears(&overwritten, PRESENT), None);
   }
}
