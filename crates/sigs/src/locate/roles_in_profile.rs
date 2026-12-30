use std::ops::Range;

use iced_x86::Mnemonic;
use phoenix_hook::arm64::Insn;

use crate::{
   Found,
   index::{
      CodeMap,
      Func,
      Isa,
      Native,
      Op,
      Reg,
      Step,
      newest_write,
   },
   locate::{
      PatchOfCode,
      terms::{
         Moment,
         Term,
         evaluate,
      },
   },
   pick::Pick,
};

const NEAR: usize = 6;

pub fn shows_all_roles(ix: &CodeMap<'_>) -> Found<Vec<PatchOfCode>> {
   let label = ix.literal(b"Collapse Roles").one("profile roles")?;
   toggle_in_place(ix, &label)
      .or_else(|inline| toggle_apart(ix, &label).map_err(|split| format!("{inline}; {split}")))
}

struct Code<'a> {
   ix:    &'a CodeMap<'a>,
   steps: Vec<Step>,
}

fn toggle_in_place(ix: &CodeMap<'_>, label: &Func<'_>) -> Found<Vec<PatchOfCode>> {
   let code = Code {
      ix,
      steps: label.plain_steps(),
   };
   let mut reads = Vec::new();
   evaluate(ix, &code.steps, |now| {
      reads.extend(offset_of_byte_read(ix.isa, now).map(|disp| (disp, now.at)));
   });
   let counted = reads.iter().map(|&(disp, _)| disp).tally().into_iter();
   let twice = counted.filter(|&(count, _)| count == 2);
   twice.decoded("the byte that says all roles show", |(_, expanded)| {
      let sites = reads.iter().filter(|&&(disp, _)| disp == expanded);
      let [first, second] = sites.map(|&(_, at)| at).collect::<Vec<_>>()[..] else {
         return Err("the byte that says all roles show isn't read a second time".to_owned());
      };
      Ok(vec![code.never_flips(first)?, code.always_skips(second)?])
   })
}

fn offset_of_byte_read(isa: Isa, now: &Moment<'_>) -> Option<isize> {
   if let Native::Arm64(Insn::LoadReg { rm, size: 1, .. }) = now.step.native {
      return isize::try_from(now.reg(rm).number()?).ok();
   }
   let (_, place) = now.step.op.load().filter(|(_, place)| place.size == 1)?;
   let past_arg = now.reg(place.base).past(&Term::given(isa, 0));
   let in_arg = past_arg.map(|past| past + place.disp);
   let anywhere = (place.base != isa.sp()).then_some(place.disp);
   in_arg.into_iter().chain(anywhere).find(|&disp| disp > 0)
}

impl Code<'_> {
   fn flips_low_bit(&self, step: &Step) -> bool {
      const EOR_ONE: u32 = 0x5200_0000;
      match step.native {
         Native::X86(Mnemonic::Xor) => self.ix.bytes(step.end() - 1) == Some([1]),
         Native::Arm64(Insn::Other(word)) => word & 0xFFFF_FC00 == EOR_ONE,
         _ => false,
      }
   }

   fn never_flips(&self, read: usize) -> Found<PatchOfCode> {
      let clears_bit = |step: &Step| {
         let bic = matches!(step.native, Native::Arm64(Insn::Bic { .. }));
         bic || self.flips_low_bit(step)
      };
      let mut after = self.steps.iter().enumerate().skip(read + 1).take(NEAR);
      let flip = after.find(|(_, step)| self.ix.isa != Isa::Aarch64 || clears_bit(step));
      let (at, flip) = flip.ok_or("no flip follows the read of the expanded byte")?;
      match flip.native {
         Native::Arm64(Insn::Bic { rn: one, .. }) => self.no_one_for(at, one),
         _ if !self.flips_low_bit(flip) => {
            Err(format!(
               "{:#x} should be an xor or bic that collapses the roles",
               flip.at
            ))
         },
         Native::Arm64(Insn::Other(eor)) => {
            const MOV: u32 = 0x2A00_03E0;
            let (to, from) = (eor & 0x1F, eor >> 5 & 0x1F);
            PatchOfCode::at(self.ix, flip.at, &(MOV | from << 16 | to).to_le_bytes())
         },
         _ => PatchOfCode::at(self.ix, flip.end() - 1, &[0]),
      }
   }

   fn no_one_for(&self, bic: usize, one: Reg) -> Found<PatchOfCode> {
      let near = &self.steps[bic.saturating_sub(NEAR)..bic];
      let set = newest_write(near, one).map(|at| &near[at]);
      let set = set.filter(|step| {
         let is_one = matches!(step.op, Op::Imm { value: 1, .. });
         is_one && matches!(step.native, Native::Arm64(Insn::MovZ { .. }))
      });
      let set = set.ok_or_else(|| format!("{:#x} should be a bic with 1", self.steps[bic].at))?;
      let zero = self.word(set)? & !(0xFFFF << 5);
      PatchOfCode::at(self.ix, set.at, &zero.to_le_bytes())
   }

   fn word(&self, step: &Step) -> Found<u32> {
      let word = self.ix.image.read_u32(step.at);
      word.ok_or_else(|| format!("there's no code at {:#x}", step.at))
   }

   fn always_skips(&self, read: usize) -> Found<PatchOfCode> {
      let read_at = self.steps[read].at;
      let near = self.steps[read.saturating_sub(NEAR)..read].iter();
      let mut skips = near
         .rev()
         .filter(|step| matches!(step.op, Op::Fork(to) if to > read_at));
      let guard = skips
         .next()
         .ok_or_else(|| format!("ahead of {read_at:#x}, nothing jumps over the roles button"))?;
      let if_equal = matches!(
         guard.native,
         Native::X86(Mnemonic::Je) | Native::Arm64(Insn::BCond { cond: 0, .. })
      );
      let patch = PatchOfCode::always(self.ix, guard)?;
      if !if_equal || patch.straddles() {
         return Err(format!(
            "the jump over the roles button at {:#x} can't be changed",
            guard.at
         ));
      }
      Ok(patch)
   }

   fn keeps(&self, step: &Step) -> Option<Reg> {
      const CSEL: u32 = 0x1A80_0000;
      match step.native {
         Native::X86(Mnemonic::Cmovne) => (0..16).find(|&reg| step.sets(reg)),
         Native::Arm64(_) => {
            let word = self.ix.image.read_u32(step.at)?;
            let picked = u8::try_from(word >> 5 & 0x1F).ok()?;
            (word & 0x7FE0_0C00 == CSEL).then_some(picked)
         },
         _ => None,
      }
   }

   fn always_selects(&self, at: usize, moves: bool) -> Found<PatchOfCode> {
      const CMOVO: u8 = 0x40;
      const CMOVAE: u8 = 0x43;
      let select = &self.steps[at];
      if self.ix.isa == Isa::Aarch64 {
         const CONDITION: u32 = 0xF << 12;
         const ALWAYS: u32 = 0xE << 12;
         let word = self.word(select)? & !CONDITION | ALWAYS;
         return PatchOfCode::at(self.ix, select.at, &word.to_le_bytes());
      }
      let near = self.steps[..at]
         .iter()
         .rev()
         .take(NEAR)
         .map(|step| step.native);
      let mut flags = near.filter_map(|native| {
         match native {
            Native::X86(set @ (Mnemonic::Test | Mnemonic::Cmp)) => Some(set),
            _ => None,
         }
      });
      if flags.next() != Some(Mnemonic::Test) {
         return Err(format!(
            "the cmovne at {:#x} has no test ahead of it",
            select.at
         ));
      }
      PatchOfCode::at(self.ix, select.end() - 2, &[if moves {
         CMOVAE
      } else {
         CMOVO
      }])
   }

   fn never_toggles(&self, range: Range<usize>) -> Found<PatchOfCode> {
      const REACH: usize = 12;
      let part = Self {
         ix:    self.ix,
         steps: self.steps[range].to_vec(),
      };
      let selects = part.steps.iter().enumerate().filter_map(|(at, step)| {
         let kept = part.keeps(step)?;
         let mut before = part.steps[at.saturating_sub(REACH)..at].iter();
         let is_two = before.any(|step| step.op.constant() == Some((kept, 2)));
         is_two.then_some(at)
      });
      part.always_selects(selects.single("toggle state select")?, false)
   }
}

fn toggle_apart(ix: &CodeMap<'_>, label: &Func<'_>) -> Found<Vec<PatchOfCode>> {
   let list = label.callers().one("listing the roles in a profile")?;
   let mut found = Vec::new();
   for section in list.callers() {
      for caller in section.callers() {
         let code = Code {
            ix,
            steps: caller.plain_steps(),
         };
         let mut helper = None;
         for (at, step) in code.steps.iter().enumerate() {
            let Some(callee) = step.op.callee() else {
               continue;
            };
            if callee != section.start {
               let shown = ix
                  .function(callee)
                  .and_then(|func| roles_on_show(ix, &func));
               helper = shown.map(|shown| (at, shown)).or(helper);
            } else if let Some((from, shown)) = helper.take() {
               found.push((shown, code.never_toggles(from..at)));
            }
         }
      }
   }
   let (shown, toggle) = found.into_iter().single("role count helper")?;
   let mut patches = shown?;
   patches.push(toggle?);
   Ok(patches)
}

fn roles_on_show(ix: &CodeMap<'_>, func: &Func<'_>) -> Option<Found<Vec<PatchOfCode>>> {
   const LARGEST: usize = 0x200;
   if func.size() > LARGEST {
      return None;
   }
   let code = Code {
      ix,
      steps: func.steps(),
   };
   let flip = code
      .steps
      .iter()
      .position(|step| code.flips_low_bit(step))?;
   let select = code
      .steps
      .iter()
      .rposition(|step| code.keeps(step).is_some())?;
   let read = flip.checked_sub(1)?;
   let flag = code.never_flips(read);
   Some(flag.and_then(|flag| Ok(vec![flag, code.always_selects(select, true)?])))
}
