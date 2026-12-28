use crate::{
   Found,
   index::{
      Func,
      Index,
      Isa,
      Op,
      Place,
      Reg,
      Step,
   },
   locate::CodePatch,
   pick::Pick,
};

const NO_THUMB: &str = "Phoenix has no Thumb-2 build for desktops";

pub fn auto_pause(ix: &Index<'_>) -> Found<CodePatch> {
   let func = ix
      .literal(b"spotify: playback auto paused")
      .one("spotify auto pause")?;
   let sites = ix.call_sites(func.start);
   if sites.is_empty() {
      return Err(format!("nothing calls the spotify auto pause at {func:?}"));
   }
   if let Some(site) = sites.into_iter().find(|&site| !keeps_argument(ix, site)) {
      return Err(format!(
         "the spotify auto pause call at {site:#x} doesn't lend its argument"
      ));
   }
   let returns: &[u8] = match ix.isa {
      #[cfg(desktop_locators)]
      Isa::X86_64 { .. } => &[0xC3],
      Isa::Aarch64 => &[0xC0, 0x03, 0x5F, 0xD6],
      Isa::Thumb2 => return Err(NO_THUMB.to_owned()),
   };
   CodePatch::at(ix, func.start, returns)
}

fn keeps_argument(ix: &Index<'_>, site: usize) -> bool {
   const REACH: usize = 3;
   let caller = ix.function(site);
   let steps = caller.map_or_else(Vec::new, |caller| caller.steps());
   let Some(at) = steps.iter().position(|step| step.at == site) else {
      return false;
   };
   let lent = at.checked_sub(1).and_then(|lend| {
      match steps[lend].op {
         Op::Offset { reg, base, offset } => Some((reg, base, offset)),
         Op::Move { dst, src } if src == ix.isa.sp() => Some((dst, src, 0)),
         _ => None,
      }
   });
   let Some((reg, base, offset)) = lent else {
      return false;
   };
   let uses = |step: &Step| {
      match step.op {
         Op::Offset {
            base: from,
            offset: at,
            ..
         }
         | Op::Load {
            base: from,
            offset: at,
            ..
         } => (from, at) == (base, offset),
         _ => false,
      }
   };
   let mut next = steps[at + 1..].iter().take(REACH);
   Some(reg) == ix.isa.arg(0)
      && next.any(|step| {
         let moved = matches!(step.op, Op::Move { src, .. } if src == base && offset == 0);
         moved
            || uses(step)
            || step
               .op
               .callee()
               .is_some_and(|stub| shared_steps(ix, stub).iter().any(uses))
      })
}

fn shared_steps(ix: &Index<'_>, stub: usize) -> Vec<Step> {
   const MOST: usize = 6;
   let mut shared = ix.outlined(stub, MOST).unwrap_or_default();
   if ix.isa == Isa::Aarch64
      && let Ok(stub) = ix.func(stub)
   {
      let steps = stub.steps().into_iter().take(MOST);
      shared.extend(steps.take_while(|step| step.op != Op::Ret && step.op.goes_to().is_none()));
   }
   shared
}

pub fn idle_activity(ix: &Index<'_>) -> Found<CodePatch> {
   let state = ix.isa.takes_after_slot(0)?;
   let shown = ix.isa.slot_arg(4);
   let flags = match ix.isa {
      #[cfg(desktop_locators)]
      Isa::X86_64 { .. } => x86::idle_flags(ix, shown),
      Isa::Aarch64 => arm64::idle_flags(ix, shown.ok_or("no fifth argument register")?),
      Isa::Thumb2 => return Err(NO_THUMB.to_owned()),
   };
   let flags = flags.into_iter().filter(|flag| {
      let func = ix.function(flag.test);
      func.is_some_and(|func| reads_idle_state(&func, flag.test, state))
   });
   let flag = flags.single("spotify idle flag")?;
   CodePatch::at(ix, flag.site, &flag.code)
}

struct IdleFlag {
   test: usize,
   site: usize,
   code: Vec<u8>,
}

fn reads_idle_state(func: &Func<'_>, test: usize, state: Reg) -> bool {
   const SINCE: isize = 8;
   let steps = func.steps();
   let before = steps.iter().take_while(|step| step.at < test);
   let reads = before.filter_map(|step| {
      let compared = step.op.compares().filter(|&(_, value)| value == 0);
      let loaded = step.op.load().map(|(_, place)| place);
      compared.map(|(place, _)| place).or(loaded)
   });
   let reads = reads
      .filter(|place| place.base == state)
      .collect::<Vec<_>>();
   let idle = reads
      .iter()
      .any(|place| place.offset == 0 && matches!(place.size, 1 | 4));
   let since = steps
      .iter()
      .take_while(|step| step.at < test)
      .filter_map(|step| step.op.load())
      .any(|(_, place)| place == Place::word(state, SINCE));
   idle && since
}

mod arm64 {
   use phoenix_hook::pattern::Pattern;

   use super::IdleFlag;
   use crate::index::{
      Index,
      Op,
      Reg,
      op,
   };

   const REG: u32 = 0x1F;
   const ZERO: u32 = 31;

   const fn field(word: u32, at: u32) -> u32 {
      word >> at & REG
   }

   const fn shown_if_ne(shown: Reg) -> u32 {
      const CSEL_NE: u32 = 0x1A80_0000 | 1 << 12;
      CSEL_NE | (shown as u32) << 16 | ZERO << 5
   }

   const fn tests_since(word: u32) -> bool {
      word & !(REG << 5) == 0xF100_001F && field(word, 5) != ZERO
   }

   fn flag(test: usize, site: usize, csel: u32) -> IdleFlag {
      const ORR_FROM_ZERO: u32 = 0x2A00_03E0;
      let mov = ORR_FROM_ZERO | csel & (REG << 16 | REG);
      IdleFlag {
         test,
         site,
         code: mov.to_le_bytes().to_vec(),
      }
   }

   pub(super) fn idle_flags(ix: &Index<'_>, shown: Reg) -> Vec<IdleFlag> {
      let tests = ix
         .image
         .scan(Pattern::new("?? ?? 00 F1 ?? 13 ?? 1A ?? ?? ?? 39"));
      let mut flags = tests
         .into_iter()
         .filter_map(|test| adjacent(ix, test, shown))
         .collect::<Vec<_>>();
      if !ix.image.has_function_starts() {
         flags.extend(scheduled(ix, shown));
         flags.sort_unstable_by_key(|flag| (flag.test, flag.site));
         flags.dedup_by_key(|flag| (flag.test, flag.site));
      }
      flags
   }

   fn adjacent(ix: &Index<'_>, test: usize, shown: Reg) -> Option<IdleFlag> {
      const STRB_TO_SP: u32 = 0x3900_03E0;
      let [cmp, csel, strb] = [0, 4, 8].map(|by| ix.image.read_u32(test + by));
      let (cmp, csel, strb) = (cmp?, csel?, strb?);
      let fits = test.is_multiple_of(4)
         && tests_since(cmp)
         && csel & !REG == shown_if_ne(shown)
         && strb & 0xFFC0_03E0 == STRB_TO_SP
         && field(strb, 0) == field(csel, 0);
      fits.then(|| flag(test, test + 4, csel))
   }

   fn scheduled(ix: &Index<'_>, shown: Reg) -> Vec<IdleFlag> {
      let wanted = shown_if_ne(shown).to_le_bytes();
      let sites = ix.image.find_bytes(&wanted[1..]).into_iter();
      let sites = sites.filter_map(|high| high.checked_sub(1));
      let sites = sites.filter(|&site| site.is_multiple_of(4) && ix.image.is_code(site));
      let flags = sites.filter_map(|site| {
         let csel = ix.image.read_u32(site)?;
         let test = test_before(ix, site)?;
         let stored = Reg::try_from(field(csel, 0)).is_ok_and(|reg| stores_flag(ix, site + 4, reg));
         (csel & !REG == shown_if_ne(shown) && stored).then(|| flag(test, site, csel))
      });
      flags.collect()
   }

   fn test_before(ix: &Index<'_>, site: usize) -> Option<usize> {
      let word = |back: usize| ix.image.read_u32(site.checked_sub(back * 4)?);
      if word(1).is_some_and(tests_since) {
         return Some(site - 4);
      }
      let is_memory = |word: u32| word >> 25 & 0b0101 == 0b0100;
      let behind = word(1).is_some_and(is_memory) && word(2).is_some_and(tests_since);
      behind.then(|| site - 8)
   }

   fn stores_flag(ix: &Index<'_>, from: usize, flag: Reg) -> bool {
      const REACH: usize = 8 * 4;
      let steps = op::decode(ix.image, ix.isa, from, from + REACH);
      let to_frame = steps.iter().position(|step| {
         let store = step.op.store().filter(|(_, place)| place.size == 1);
         store.is_some_and(|(value, place)| {
            value == op::Value::Reg(flag) && place.base == ix.isa.sp()
         })
      });
      let ends = |step: &op::Step| {
         step.sets(flag) || step.op == Op::Ret || step.op.is_branch() || step.op.goes_to().is_some()
      };
      to_frame.is_some_and(|at| !steps[..at].iter().any(ends))
   }
}

#[cfg(desktop_locators)]
mod x86 {
   use iced_x86::{
      Mnemonic,
      OpKind,
      Register,
   };
   use phoenix_hook::pattern::Pattern;

   use super::IdleFlag;
   use crate::index::{
      Index,
      Reg,
      op,
   };

   const AND_TO_CMP: u8 = 0x39;

   pub(super) fn idle_flags(ix: &Index<'_>, shown: Option<Reg>) -> Vec<IdleFlag> {
      let tests = ix.image.scan(Pattern::new("?? 85 ?? 0F 94 ??")).into_iter();
      let tests = tests.filter(|&test| tests_since_and_shown(ix, test, shown));
      let flags = tests.map(|test| {
         IdleFlag {
            test,
            site: test + 1,
            code: vec![AND_TO_CMP],
         }
      });
      flags.collect()
   }

   fn instructions(ix: &Index<'_>, at: usize, count: usize) -> Vec<iced_x86::Instruction> {
      const LONGEST: usize = 15;
      let steps = op::decode_head(ix.image, ix.isa, at, at + count * LONGEST, count);
      steps.iter().filter_map(|step| ix.x86(step)).collect()
   }

   fn tests_since_and_shown(ix: &Index<'_>, site: usize, shown: Option<Reg>) -> bool {
      const SIXTH: u64 = 0x30;
      let [test, set, and] = instructions(ix, site, 3)[..] else {
         return false;
      };
      let (since, flag) = (test.op0_register(), set.op0_register());
      let mnemonics = [test, set, and].map(|insn| insn.mnemonic());
      let fits = mnemonics == [Mnemonic::Test, Mnemonic::Sete, Mnemonic::And]
         && since.is_gpr64()
         && flag.is_gpr8()
         && test.op1_register() == since
         && and.op0_register() == flag;
      let other = and.op1_register();
      match shown {
         _ if !fits => false,
         Some(shown) => other.is_gpr8() && other.full_register().number() == usize::from(shown),
         None => {
            let frame = ix.function(site).and_then(|func| frame(ix, func.start));
            and.op1_kind() == OpKind::Memory
               && and.memory_base() == Register::RSP
               && and.memory_index() == Register::None
               && frame.is_some_and(|frame| and.memory_displacement64() == frame + SIXTH)
         },
      }
   }

   fn frame(ix: &Index<'_>, start: usize) -> Option<u64> {
      const PROLOGUE: usize = 12;
      let steps = instructions(ix, start, PROLOGUE);
      let is_push = |insn: &&iced_x86::Instruction| {
         insn.mnemonic() == Mnemonic::Push && insn.op0_kind() == OpKind::Register
      };
      let pushes = steps.iter().take_while(is_push).count();
      let sub = steps.get(pushes)?;
      let lowers = sub.mnemonic() == Mnemonic::Sub && sub.op0_register() == Register::RSP;
      let by = sub.try_immediate(1).ok().filter(|_| lowers)?;
      Some(8 * pushes as u64 + by)
   }
}
