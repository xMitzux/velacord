use std::collections::BTreeSet;

use phoenix_hook::arm64::Insn;

use crate::{
   Found,
   index::{
      Func,
      Index,
      Isa,
      Native,
      Op,
      Reg,
      Step,
   },
   locate::CodePatch,
};

const NEEDS_NITRO: isize = 0x58;
const NO_SELECT: isize = 0x5A;

pub fn sticker_send(ix: &Index<'_>) -> Found<usize> {
   let span = ix
      .literal(b"::chat_send_sticker_now::{{closure}}")
      .one("sticker send span")?;
   let update = span.callers().one("sticker send update")?;
   update.callers().one("sticker send").map(|func| func.start)
}

pub fn locked_gates(ix: &Index<'_>) -> Found<[CodePatch; 2]> {
   let mut seen = BTreeSet::new();
   let mut found = Vec::new();
   for closure in ix.source("sticker_picker.rs") {
      for callee in closure.calls() {
         if seen.insert(callee)
            && let Ok(press) = ix.func(callee)
            && let Some(gates) = gates(ix, &press)
         {
            found.push(gates);
         }
      }
   }
   let [needs_nitro, no_select] = crate::one("sticker picker gates", &found)?;
   match ix.isa {
      #[cfg(desktop_locators)]
      Isa::X86_64 { .. } => {
         Ok([
            x86_cond(ix, needs_nitro, 0x1)?,
            x86_cond(ix, no_select, 0x0)?,
         ])
      },
      Isa::Aarch64 => {
         let Op::Branch(second) = needs_nitro.op else {
            return Err(format!("{:#x} is no branch", needs_nitro.at));
         };
         Ok([
            CodePatch::at(
               ix,
               needs_nitro.at,
               &crate::locate::arm64_b(needs_nitro.at, second)?.to_le_bytes(),
            )?,
            CodePatch::at(ix, no_select.at, &ARM64_NOP.to_le_bytes())?,
         ])
      },
      Isa::Thumb2 => Err("Desktop Phoenix has no Thumb-2 build".into()),
   }
}

const ARM64_NOP: u32 = 0xD503_201F;

fn gates(ix: &Index<'_>, press: &Func<'_>) -> Option<[Step; 2]> {
   let steps = press.steps();
   let reach = if ix.image.function_starts.is_none() {
      2
   } else {
      1
   };
   let tested = |at: usize, offset: isize| -> Option<(Step, Option<Reg>)> {
      match steps[at].op {
         Op::CmpMem {
            offset: off,
            size: 1,
            value: 0,
            ..
         } if off == offset => Some((*steps.get(at + 1)?, None)),
         Op::Load {
            reg,
            offset: off,
            size: 1,
            ..
         } if off == offset => {
            let branch = steps[at + 1..].iter().take(reach).find(|step| {
               matches!(step.op, Op::Branch(_) | Op::Jump(_) | Op::Call(_) | Op::Ret)
                  || step.writes & (1 << reg) != 0
            })?;
            matches!(branch.op, Op::Branch(_)).then_some((*branch, Some(reg)))
         },
         _ => None,
      }
   };
   (0..steps.len()).find_map(|at| {
      let (needs_nitro, first) = tested(at, NEEDS_NITRO)?;
      let Op::Branch(second) = needs_nitro.op else {
         return None;
      };
      let next = steps.iter().position(|step| step.at == second)?;
      let spills = steps[next..]
         .iter()
         .take_while(|step| matches!(step.op, Op::Store { base, .. } if base == ix.isa.sp()))
         .count();
      let (no_select, again) = tested(next + spills, NO_SELECT)?;
      (branches_on(needs_nitro, first, false) && branches_on(no_select, again, true))
         .then_some([needs_nitro, no_select])
   })
}

fn branches_on(branch: Step, reg: Option<Reg>, set: bool) -> bool {
   match (branch.native, reg) {
      #[cfg(desktop_locators)]
      (Native::X86(mnemonic), None) => {
         use iced_x86::Mnemonic;
         mnemonic == if set { Mnemonic::Jne } else { Mnemonic::Je }
      },
      (
         Native::Arm64(Insn::Tbz {
            rt,
            bit: 0,
            nonzero,
            ..
         }),
         Some(reg),
      ) => rt == reg && nonzero == set,
      _ => false,
   }
}

#[cfg(desktop_locators)]
fn x86_cond(ix: &Index<'_>, branch: Step, cond: u8) -> Found<CodePatch> {
   match ix.image.read(branch.at, 2) {
      Some(&[0x0F, near]) if near & 0xF0 == 0x80 => {
         CodePatch::at(ix, branch.at + 1, &[0x80 | cond])
      },
      Some(&[short, _]) if short & 0xF0 == 0x70 => CodePatch::at(ix, branch.at, &[0x70 | cond]),
      _ => Err(format!("{:#x} is no conditional jump", branch.at)),
   }
}
