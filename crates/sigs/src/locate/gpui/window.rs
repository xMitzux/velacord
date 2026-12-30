use iced_x86::{
   Mnemonic,
   OpKind,
   Register,
};
use phoenix_hook::{
   arm64::Insn,
   image::Format,
};

use crate::{
   Found,
   index::{
      CodeMap,
      Func,
      Isa,
      Native,
      Op,
      Place,
      Reg,
      Step,
      flow::Val,
   },
   locate::terms::gpr,
   pick::Pick,
};

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct WindowValidation {
   pub disp:    usize,
   pub message: u32,
}

const FIRST_MESSAGE: u32 = 0x401;
const UPDATE_NOW: u32 = 0x405;

pub fn window_validation(ix: &CodeMap<'_>) -> Found<WindowValidation> {
   const WHAT: &str = "GPUI checking a window";
   let (disp, message) = match (ix.isa, ix.image.format) {
      (Isa::Aarch64, Format::Pe) => {
         let offsets = arm64_checks(&procedure_of_window(ix)?.steps()).into_iter();
         (offsets.single(WHAT)?, UPDATE_NOW)
      },
      (Isa::X86_64 { win64: true }, _) => {
         let steps = procedure_of_window(ix)?.steps();
         let checks = (0..steps.len()).filter_map(|at| x86_check(ix, &steps, at));
         checks.agreed(WHAT)?
      },
      _ => return Err("only Windows has a window procedure of GPUI".to_owned()),
   };
   if !(0x400..=0x4000).contains(&disp) {
      return Err(format!("{WHAT} reads far off at {disp:#x}"));
   }
   Ok(WindowValidation { disp, message })
}

struct Handled {
   mask: u64,
   last: u64,
}

fn x86_check(ix: &CodeMap<'_>, steps: &[Step], at: usize) -> Option<(usize, u32)> {
   const BIAS: isize = -FIRST_MESSAGE.cast_signed() as isize;
   const REACH: usize = 8;
   const RSP_RBP: [Reg; 2] = [4, 5];
   let Op::Offset {
      reg: index,
      disp: BIAS,
      ..
   } = steps[at].op
   else {
      return None;
   };
   let tests_bit = |step: &Step| matches!(step.native, Native::X86(Mnemonic::Bt));
   let rest = &steps[at + 1..];
   let test = rest.iter().take(REACH).position(tests_bit)?;
   let bits = ix.x86(&rest[test])?;
   let mut before = rest[..test].iter().map(|step| step.op);
   let last = before.clone().find_map(|op| {
      match op {
         Op::Cmp { reg, value } if reg == index => Some(value),
         _ => None,
      }
   })?;
   let masks = |op: Op| {
      op.constant()
         .filter(|&(reg, _)| gpr(bits.op0_register()) == Some(reg))
   };
   let (_, mask) = before.by_ref().rev().find_map(masks)?;
   if gpr(bits.op1_register()) != Some(index) || !(1..64).contains(&last) || mask >> last > 1 {
      return None;
   }
   let handled = Handled { mask, last };
   let after = &rest[test + 1..];
   let is_setup = |step: &Step| {
      let from = step.op.load().map(|(_, place)| place.base);
      step.op.is_branch() || from.is_some_and(|base| RSP_RBP.contains(&base))
   };
   let first = after.iter().find(|step| !is_setup(step));
   if let Some((_, place)) = first.and_then(|step| checked(ix, step)) {
      return Some((place, forced_message(ix, after, &handled)?));
   }
   let (callee, moved) = handler_call(ix, after)?;
   let head = callee.steps();
   let disp = moved.checked_add(check_in_handler(ix, &head)?)?;
   Some((disp, forced_message(ix, &head, &handled)?))
}

fn checked(ix: &CodeMap<'_>, step: &Step) -> Option<([Reg; 2], usize)> {
   if !matches!(step.native, Native::X86(Mnemonic::Cmp)) {
      return None;
   }
   let insn = ix.x86(step)?;
   let base = insn.memory_base();
   let is_field = insn.op0_kind() == OpKind::Register
      && insn.op1_kind() == OpKind::Memory
      && insn.memory_size().size() == 8
      && insn.memory_index() == Register::None
      && !matches!(base, Register::RSP | Register::RBP);
   let regs = [gpr(insn.op0_register())?, gpr(base)?];
   let disp = usize::try_from(insn.memory_displacement64()).unwrap_or(usize::MAX);
   is_field.then_some((regs, disp))
}

fn check_in_handler(ix: &CodeMap<'_>, head: &[Step]) -> Option<usize> {
   const HEAD: usize = 16;
   let (this, wparam) = (ix.isa.arg(0)?, ix.isa.arg(3)?);
   head
      .iter()
      .take(HEAD)
      .take_while(|step| !step.sets(this) && !step.sets(wparam))
      .filter_map(|step| checked(ix, step))
      .find_map(|(regs, disp)| (regs == [wparam, this]).then_some(disp))
}

fn handler_call<'ix>(ix: &'ix CodeMap<'ix>, steps: &[Step]) -> Option<(Func<'ix>, usize)> {
   const REACH: usize = 16;
   let this = ix.isa.arg(0)?;
   let mut moved = 0_usize;
   for step in steps.iter().take(REACH) {
      match step.op {
         Op::Call(handler) => return Some((ix.func(handler).ok()?, moved)),
         Op::Offset { reg, base, disp } if [reg, base] == [this, this] => {
            moved = moved.checked_add_signed(disp)?;
         },
         _ if step.sets(this) => return None,
         _ => {},
      }
   }
   None
}

fn forced_message(ix: &CodeMap<'_>, steps: &[Step], handled: &Handled) -> Option<u32> {
   const CASE: usize = 4;
   let table = jump_table(steps)?;
   let sets_flag = Op::Imm {
      reg:   ix.isa.arg(2)?,
      value: 1,
   };
   let body = ix.function(steps.first()?.at)?.steps();
   let forces = |&case: &u32| {
      let entry = table + case as usize * CASE;
      let relative = ix.bytes(entry).map(i32::from_le_bytes);
      let target = relative.and_then(|by| table.checked_add_signed(by as isize));
      let Some(from) = body.iter().position(|step| Some(step.at) == target) else {
         return false;
      };
      let mut set = false;
      for step in body[from..].iter().take(CASE) {
         if step.op.callee().is_some() {
            return set;
         }
         set |= step.op == sets_flag;
      }
      false
   };
   (0..=u32::try_from(handled.last).ok()?)
      .filter(|&case| handled.mask >> case & 1 != 0)
      .filter(forces)
      .lone()
      .map(|case| FIRST_MESSAGE + case)
}

fn jump_table(steps: &[Step]) -> Option<usize> {
   const REACH: usize = 24;
   steps.iter().take(REACH).enumerate().find_map(|(at, step)| {
      let (table, target) = step.op.address()?;
      let reads_entry = |step: &Step| {
         matches!(step.op, Op::LoadAt { base, scale: 4, size: 4, .. } if base == table)
      };
      let next = steps[at + 1..].iter().take(2);
      next.clone().any(reads_entry).then_some(target)
   })
}

const fn arm_word(step: &Step) -> Option<u32> {
   if let Native::Arm64(Insn::Other(word)) = step.native {
      Some(word)
   } else {
      None
   }
}

fn arm64_checks(steps: &[Step]) -> Vec<usize> {
   (0..steps.len())
      .filter_map(|at| {
         let owner = arm64_check(&steps[at..])?;
         Some(owner.field().unwrap_or(usize::MAX))
      })
      .collect()
}

fn arm64_check(steps: &[Step]) -> Option<Place> {
   const REACH: usize = 10;
   const FRAME: [Reg; 2] = [29, 31];
   const SHIPPED: u64 = (UPDATE_NOW - FIRST_MESSAGE) as u64;
   let (first, rest) = steps.split_first()?;
   let near = &rest[..rest.len().min(REACH)];
   let index = arm_word(first)
      .filter(|word| word & 0x7FFF_FC00 == 0x5100_0000 | FIRST_MESSAGE << 10)
      .map(|word| (word & 0x1F) as Reg)?;
   let shifts = |step: &Step| {
      let shift = arm_word(step).filter(|word| word & 0x7FE0_F800 == 0x1AC0_2000);
      shift.is_some_and(|word| (word >> 16 & 0x1F) as Reg == index)
   };
   let is_bound = |step: &Step| matches!(step.op, Op::Cmp { reg, value } if reg == index && (SHIPPED..64).contains(&value));
   let after = &near[near.iter().position(shifts)? + 1..];
   let owner = after.iter().enumerate().find_map(|(at, step)| {
      let (reg, place) = step.op.load().filter(|(_, place)| place.size == 8)?;
      let compares = |step: &Step| {
         matches!(step.native, Native::Arm64(Insn::CmpReg { rm, wide: true, .. }) if rm == reg)
      };
      let mut unchanged = after[at + 1..]
         .iter()
         .take(3)
         .take_while(|step| !step.sets(reg));
      unchanged.any(compares).then_some(place)
   })?;
   (near.iter().any(is_bound) && !FRAME.contains(&owner.base)).then_some(owner)
}

fn procedure_of_window<'ix>(ix: &'ix CodeMap<'ix>) -> Found<Func<'ix>> {
   const PROC: isize = 8;
   const CLASS_NAME: isize = 0x40;
   let name = "Zed::Window\0".encode_utf16().flat_map(u16::to_le_bytes);
   let mut procs = Vec::new();
   for text in ix.text(&name.collect::<Vec<_>>()) {
      for func in ix.funcs(ix.uses(text)).iter() {
         let body = func.body();
         let stored = body.lines().flat_map(|line| {
            let words = line.op().stores().filter(|(_, place)| place.size == 8);
            words.filter_map(move |(value, place)| Some((line.on_stack(place)?, line.value(value))))
         });
         let stored = stored.collect::<Vec<_>>();
         let named = stored.iter().filter(|(_, value)| *value == Val::Addr(text));
         for class in named.map(|(slot, _)| slot - CLASS_NAME) {
            procs.extend(stored.iter().filter_map(|&(slot, value)| {
               match value {
                  Val::Addr(proc) if slot == class + PROC && ix.func(proc).is_ok() => Some(proc),
                  _ => None,
               }
            }));
         }
      }
   }
   ix.func(procs.into_iter().agreed("Zed::Window WndProc")?)
}
