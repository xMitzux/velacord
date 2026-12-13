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
      Step,
      Value,
      flow,
   },
   locate::mana_theme::scene_draw,
   one,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowFrames {
   pub damage_switch: usize,
   pub present:       usize,
   pub needs_present: usize,
}

const WIN64_VOLATILE: u32 = 0b1111_0000_0111;
const SYSV_VOLATILE: u32 = 0b1111_1100_0111;
const RCX: Reg = 1;
const RDX: Reg = 2;
const RSI: Reg = 6;
const RDI: Reg = 7;
const RC_VALUE: isize = 16;

pub fn window_frames(ix: &Index<'_>) -> Found<WindowFrames> {
   let Isa::X86_64 { win64 } = ix.isa else {
      return Err("window frames are located on x86-64 only".to_owned());
   };
   if ix.image.format == phoenix_hook::image::Format::MachO {
      return Err("window frames are located on Windows and Linux only".to_owned());
   }
   let draw = ix.func(scene_draw(ix)?.draw)?;
   let (present, needs_present) = window_present(ix, &draw, CallConv::of(win64))?;
   Ok(WindowFrames {
      damage_switch: damage_switch(ix)?,
      present,
      needs_present,
   })
}

#[derive(Clone, Copy)]
struct CallConv {
   this:     Reg,
   second:   Reg,
   volatile: u32,
}

impl CallConv {
   const fn of(win64: bool) -> Self {
      if win64 {
         Self {
            this:     RCX,
            second:   RDX,
            volatile: WIN64_VOLATILE,
         }
      } else {
         Self {
            this:     RDI,
            second:   RSI,
            volatile: SYSV_VOLATILE,
         }
      }
   }
}

fn damage_switch(ix: &Index<'_>) -> Found<usize> {
   use iced_x86::{
      Decoder,
      DecoderOptions,
   };

   let reader = ix
      .literal(b"DISCORD_GPUI_DAMAGE")
      .one("damage switch reader")?;
   let steps = reader.steps();
   let mut globals = steps
      .iter()
      .filter_map(|step| {
         match step.op {
            Op::Global {
               target,
               store: false,
            } => Some(target),
            _ => None,
         }
      })
      .collect::<Vec<_>>();
   globals.sort_unstable();
   globals.dedup();
   let switch = one("damage switch", &globals)?;
   let byte = |step: &Step| {
      ix.image
         .read(step.at, usize::from(step.len))
         .is_some_and(|code| {
            let access = Decoder::with_ip(64, code, step.at as u64, DecoderOptions::NONE).decode();
            access.memory_size().size() == 1
         })
   };
   let wide = steps
      .iter()
      .any(|step| matches!(step.op, Op::Global { target, .. } if target == switch) && !byte(step));
   if wide {
      return Err(format!(
         "the damage switch at {switch:#x} isn't accessed as a byte"
      ));
   }
   Ok(switch)
}

fn window_present(ix: &Index<'_>, draw: &Func<'_>, conv: CallConv) -> Found<(usize, usize)> {
   const LEVELS: usize = 4;
   let mut up = Vec::new();
   let mut level = draw.callers();
   for _ in 0..LEVELS {
      up.extend(level.iter().map(|func| func.start));
      level = level.callers();
   }
   let slots = vtable_slots(ix, up);
   if slots.is_empty() {
      return Err("no vtable holds a method that reaches the renderer draw".to_owned());
   }
   one("Window::present", &presents(ix, &slots, conv))
}

fn vtable_slots(ix: &Index<'_>, starts: impl IntoIterator<Item = usize>) -> Vec<isize> {
   let mut slots = starts
      .into_iter()
      .flat_map(|start| ix.image.pointers_to(start))
      .filter_map(|slot| vtable_offset(ix, slot))
      .collect::<Vec<_>>();
   slots.sort_unstable();
   slots.dedup();
   slots
}

fn slot_call(ix: &Index<'_>, step: &Step) -> Option<isize> {
   use iced_x86::{
      Decoder,
      DecoderOptions,
      FlowControl,
      OpKind,
      Register,
   };

   if let Some(slot) = loaded_slot(step) {
      return Some(slot);
   }
   if step.op != Op::Other || !flow::calls(step) {
      return None;
   }
   let code = ix.image.read(step.at, usize::from(step.len))?;
   let call = Decoder::with_ip(64, code, step.at as u64, DecoderOptions::NONE).decode();
   let through_field = call.flow_control() == FlowControl::IndirectCall
      && call.op0_kind() == OpKind::Memory
      && call.memory_base() != Register::None
      && call.memory_base() != Register::RIP
      && call.memory_index() == Register::None;
   if !through_field {
      return None;
   }
   isize::try_from(call.memory_displacement64().cast_signed()).ok()
}

const fn loaded_slot(step: &Step) -> Option<isize> {
   match step.op {
      Op::Load {
         offset, size: 8, ..
      } => Some(offset),
      _ => None,
   }
}

fn presents(ix: &Index<'_>, slots: &[isize], conv: CallConv) -> Vec<(usize, usize)> {
   const HEAD: usize = 128;
   let shaped = |head: &[Step]| {
      head
         .iter()
         .any(|step| slot_call(ix, step).is_some_and(|slot| slots.contains(&slot)))
         && head.iter().any(|step| {
            matches!(step.op, Op::Store {
               value: Value::Imm(0),
               offset: RC_VALUE,
               size: 1,
               ..
            })
         })
   };
   let mut found = ix
      .heads(HEAD, shaped)
      .iter()
      .filter_map(|func| {
         let needs_present = cleared_cell(&func.steps(), slots, conv, |step| slot_call(ix, step))?;
         Some((func.start, needs_present))
      })
      .collect::<Vec<_>>();
   found.sort_unstable();
   found.dedup();
   found
}

fn cleared_cell(
   steps: &[Step],
   slots: &[isize],
   conv: CallConv,
   slot_of: impl Fn(&Step) -> Option<isize>,
) -> Option<usize> {
   let mut holders = 1u32 << conv.this;
   let mut argument = false;
   let mut method = None::<Reg>;
   let mut called = false;
   let mut fields = [None::<isize>; 16];
   for step in steps {
      let held = |reg: Reg| holders & 1 << reg != 0;
      let calls = flow::calls(step);
      let slot = slot_of(step).is_some_and(|slot| slots.contains(&slot));
      called |= calls && argument && (slot || method.is_some());
      let method_in = match step.op {
         Op::Load { reg, .. } if slot => Some(reg),
         _ => None,
      };
      let mut passes = false;
      let mut loaded = None;
      match step.op {
         Op::Offset { reg, base, .. } if reg == conv.second && held(base) => passes = true,
         Op::Load {
            reg,
            base,
            offset,
            size: 8,
         } if called && held(base) => loaded = Some((reg, offset)),
         Op::Store {
            value: Value::Imm(0),
            base,
            offset: RC_VALUE,
            size: 1,
         } if called => {
            if let Some(field) = fields.get(usize::from(base)).copied().flatten() {
               return usize::try_from(field).ok();
            }
         },
         _ => {},
      }
      let clobbered = step.writes | if calls { conv.volatile } else { 0 };
      for (reg, field) in fields.iter_mut().enumerate() {
         if clobbered & 1 << reg != 0 {
            *field = None;
         }
      }
      argument = passes || (argument && clobbered & 1 << conv.second == 0);
      if method.is_some_and(|reg| clobbered & 1 << reg != 0) {
         method = None;
      }
      method = method_in.or(method);
      if let Some((reg, offset)) = loaded
         && let Some(field) = fields.get_mut(usize::from(reg))
      {
         *field = Some(offset);
      }
      let mut next = holders & !clobbered;
      if let Op::Move { dst, src } = step.op
         && held(src)
      {
         next |= 1 << dst;
      }
      holders = next;
   }
   None
}

fn vtable_offset(ix: &Index<'_>, slot: usize) -> Option<isize> {
   const WORDS: usize = 256;
   let image = &ix.image;
   let entry =
      |word: usize| word == 0 || image.segments.iter().any(|segment| segment.contains(word));
   let mut start = None;
   for back in 1..WORDS {
      let word = image.read_usize(slot.checked_sub(back * 8)?)?;
      if word.is_power_of_two() && word <= 64 {
         start = slot.checked_sub((back + 2) * 8);
         break;
      }
      if !entry(word) {
         return None;
      }
   }
   let start = start?;
   let size = image.read_usize(start + 8)?;
   let header = size < 1 << 20
      && image
         .read_usize(start)
         .is_some_and(|drop| image.is_code(drop));
   header.then(|| isize::try_from(slot - start).ok()).flatten()
}

#[cfg(test)]
mod tests {
   use super::*;
   use crate::index::Native;

   const RAX: Reg = 0;
   const RBX: Reg = 3;
   const R8: Reg = 8;

   const fn step(op: Op, writes: u32) -> Step {
      Step {
         at: 0,
         len: 1,
         op,
         writeback: None,
         writes,
         native: Native::X86(iced_x86::Mnemonic::Nop),
      }
   }

   const fn load(reg: Reg, base: Reg, offset: isize) -> Step {
      step(
         Op::Load {
            reg,
            base,
            offset,
            size: 8,
         },
         1 << reg,
      )
   }

   const fn call() -> Step {
      Step {
         native: Native::X86(iced_x86::Mnemonic::Call),
         ..step(Op::Other, 1 << RAX)
      }
   }
   const PRESENT_SLOT: isize = 0x28;

   fn present_steps() -> Vec<Step> {
      vec![
         step(Op::Move { dst: RBX, src: RCX }, 1 << RBX),
         step(
            Op::Offset {
               reg:    RDX,
               base:   RBX,
               offset: 0x100,
            },
            1 << RDX,
         ),
         load(RAX, R8, PRESENT_SLOT),
         call(),
         load(RSI, RBX, 0x2F0),
         step(
            Op::Store {
               value:  Value::Imm(0),
               base:   RSI,
               offset: RC_VALUE,
               size:   1,
            },
            0,
         ),
      ]
   }

   #[test]
   fn finds_the_cell_present_clears_after_drawing() {
      let win64 = CallConv::of(true);
      let steps = present_steps();
      assert_eq!(
         cleared_cell(&steps, &[PRESENT_SLOT], win64, loaded_slot),
         Some(0x2F0)
      );
      assert_eq!(
         cleared_cell(&steps, &[PRESENT_SLOT + 8], win64, loaded_slot),
         None
      );
   }

   #[test]
   fn present_calls_the_method_with_the_argument_still_in_place() {
      let win64 = CallConv::of(true);
      let mut uncalled = present_steps();
      uncalled.remove(3);
      assert_eq!(
         cleared_cell(&uncalled, &[PRESENT_SLOT], win64, loaded_slot),
         None
      );
      let mut overwritten = present_steps();
      overwritten.insert(3, load(RDX, R8, 0));
      assert_eq!(
         cleared_cell(&overwritten, &[PRESENT_SLOT], win64, loaded_slot),
         None
      );
   }
}
