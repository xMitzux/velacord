use std::collections::HashMap;

use phoenix_hook::arm64::Insn;

use crate::{
   Found,
   index::{
      Body,
      Func,
      Index,
      Isa,
      Line,
      Native,
      Op,
      Place,
      Reg,
      Step,
      flow::Val,
   },
   locate::CodePatch,
   pick::Pick,
};

pub fn stay_after_forward(ix: &Index<'_>) -> Found<CodePatch> {
   const X86_RET: [u8; 1] = [0xC3];
   const ARM64_RET: u32 = 0xD65F_03C0;
   let dialog = ix.isa.takes(0)?;
   let toasts = ix.literal(b"Message forwarded!");
   let around = toasts.callers();
   let dialogs = toasts
      .iter()
      .chain(around.iter())
      .copied()
      .collect::<Vec<_>>();
   let switches = dialogs
      .iter()
      .flat_map(|func| {
         let calls = func.calls().into_iter();
         calls.map(|callee| func.through_outlined(callee).unwrap_or(callee))
      })
      .filter(|&callee| is_switch(ix, callee, dialog))
      .settled();
   if switches.is_empty() {
      return inlined_switch(ix, &dialogs, dialog);
   }
   let switch = switches.into_iter().single("forward channel switch")?;
   match ix.isa {
      #[cfg(desktop_locators)]
      Isa::X86_64 { .. } => CodePatch::at(ix, switch, &X86_RET),
      Isa::Aarch64 => CodePatch::at(ix, switch, &ARM64_RET.to_le_bytes()),
      Isa::Thumb2 => Err("no desktop build runs Thumb-2".to_owned()),
   }
}

fn one_target_test(steps: &[Step], at: usize) -> Option<(Place, usize)> {
   if let Some((len, 1)) = steps[at].op.compares() {
      return (len.size == 8).then_some((len, at + 1));
   }
   let (reg, len) = steps[at].op.load()?;
   let compared = steps.get(at + 1)?.op == Op::Cmp { reg, value: 1 };
   (len.size == 8 && compared).then_some((len, at + 2))
}

fn is_switch(ix: &Index<'_>, start: usize, dialog: Reg) -> bool {
   const LARGEST: usize = 0x80;
   let Some(func) = ix.func(start).ok().filter(|func| func.size() <= LARGEST) else {
      return false;
   };
   let steps = func.steps();
   let len = (0..steps.len())
      .filter_map(|at| one_target_test(&steps, at))
      .find(|(len, _)| len.base == dialog);
   len.is_some_and(|(len, _)| {
      let targets = Place::word(dialog, len.offset - 8);
      let reads_targets = |op: Op| op.load().is_some_and(|(_, place)| place == targets);
      let moves_on = |op: Op| {
         matches!(op, Op::Offset { reg, base, offset: 1.. } if reg == dialog && base == dialog)
      };
      func.has(reads_targets) && func.has(moves_on)
   })
}

struct Skip {
   test:   Step,
   branch: Step,
}

fn inlined_switch(ix: &Index<'_>, dialogs: &[Func<'_>], dialog: Reg) -> Found<CodePatch> {
   let mut skips = dialogs
      .iter()
      .flat_map(|func| {
         let body = Body::given(ix, func.flat_steps(), &[(dialog, 0)]);
         let body = Body::given(ix, reloaded(ix, &body), &[(dialog, 0)]);
         (0..body.steps.len())
            .filter_map(|at| skip_at(&body, at))
            .collect::<Vec<_>>()
      })
      .collect::<Vec<_>>();
   skips.sort_unstable_by_key(|skip| skip.branch.at);
   skips.dedup_by_key(|skip| skip.branch.at);
   let Skip { test, branch } = skips.into_iter().single("inlined forward channel switch")?;

   let unequal = match branch.native {
      Native::Arm64(insn) => matches!(insn, Insn::BCond { cond: 1, .. }),
      #[cfg(desktop_locators)]
      Native::X86(mnemonic) => mnemonic == iced_x86::Mnemonic::Jne,
      Native::Thumb(_) => false,
   };
   let patch = CodePatch::always(ix, &branch)?;
   if unequal && !(patch.len == 2 && patch.straddles()) {
      return Ok(patch);
   }
   let compares_with_1 =
      |code: &[u8]| code.iter().take(2).any(|&byte| byte == 0x83) && code.last() == Some(&1);
   let compare = ix.image.read(test.at, usize::from(test.len));
   if unequal
      && test.op.compares().is_some()
      && test.end() == branch.at
      && compare.is_some_and(compares_with_1)
   {
      const NEVER: [u8; 1] = [0x80];
      return CodePatch::at(ix, branch.at - 1, &NEVER);
   }
   Err(format!(
      "the inlined forward switch at {:#x} can't be patched",
      branch.at
   ))
}

fn skip_at(body: &Body, at: usize) -> Option<Skip> {
   const REACH: usize = 32;
   let (len, branch) = one_target_test(&body.steps, at)?;
   let origin = body.line(at)?.reg(len.base).given()?;
   let is_dialog = |line: &Line<'_>, reg: Reg| line.reg(reg).given() == Some(origin);
   if !body.steps.get(branch)?.op.is_branch() {
      return None;
   }
   let opened = body.after(branch).take(REACH);
   let reads_targets = opened.clone().any(|line| {
      let word = line.op().load().map(|(_, place)| place);
      word.is_some_and(|place| {
         place == Place::word(place.base, len.offset - 8) && is_dialog(&line, place.base)
      })
   });
   let moves_on = opened.clone().any(
      |line| matches!(line.op(), Op::Offset { base, offset: 1.., .. } if is_dialog(&line, base)),
   );
   (reads_targets && moves_on).then(|| {
      Skip {
         test:   body.steps[at],
         branch: body.steps[branch],
      }
   })
}

fn reloaded(ix: &Index<'_>, body: &Body) -> Vec<Step> {
   let sp = ix.isa.sp();
   let mut steps = body.steps.clone();
   let mut saved = HashMap::<isize, Option<isize>>::new();
   for line in body.lines() {
      for (value, place) in line.op().stores() {
         let held = line.value(value).given().filter(|_| place.size == 8);
         saved.extend(line.on_stack(place).map(|slot| (slot, held)));
      }
      if let Some((reg, place)) = line.op().load()
         && place.size == 8
         && let Some(&Some(held)) = line.on_stack(place).and_then(|slot| saved.get(&slot))
         && let (Val::Stack(now), Val::Stack(held)) = (line.reg(sp), Val::from_given(held))
      {
         steps[line.at].op = Op::Offset {
            reg,
            base: sp,
            offset: held - now,
         };
      }
   }
   steps
}
