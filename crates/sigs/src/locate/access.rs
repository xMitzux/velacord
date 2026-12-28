use phoenix_hook::arm64::Insn;

use super::CodePatch;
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
      flow,
   },
   pick::Pick,
};

#[cfg(desktop_locators)] mod x86;

pub const NO_GATE: [u8; 8] = [0x40, 0x00, 0x80, 0x52, 0xC0, 0x03, 0x5F, 0xD6];
pub const RETURN_FALSE: [u8; 8] = [0x00, 0x00, 0x80, 0x52, 0xC0, 0x03, 0x5F, 0xD6];
pub const X86_RETURN_FALSE: [u8; 3] = [0x31, 0xC0, 0xC3];

const READ: &str = "access gate read";
const ENFORCED: &str = "client_access::enforced";

pub fn access_gate<'ix>(ix: &'ix Index<'ix>) -> Found<Func<'ix>> {
   let texts = [
      b"desktop_access_gate_blocked".as_slice(),
      b"access gate shown blocked",
   ];
   let pages = texts.into_iter().flat_map(|text| ix.literal(text));
   let pages = ix.funcs(pages.map(|page| page.start));
   if pages.is_empty() {
      return Err("no function shows the access gate".to_owned());
   }
   let reads = pages.iter().filter_map(|page| {
      let read = read_behind_stub(ix, page);
      read.or_else(|_| read_before_compare(ix, page)).ok()
   });
   ix.funcs(reads.map(|read| read.start)).one(READ)
}

fn read_behind_stub<'ix>(ix: &'ix Index<'ix>, page: &Func<'_>) -> Found<Func<'ix>> {
   const LARGEST_STUB: usize = 64;
   let calls = page.calls();
   let reads = calls.array_windows().filter_map(|&[stub, read]| {
      let stub = ix.func(stub).ok()?;
      let forwards = stub.size() <= LARGEST_STUB && stub.calls().first() == Some(&read);
      ix.func(read).ok().filter(|_| forwards)
   });
   reads.single(READ)
}

fn read_before_compare<'ix>(ix: &'ix Index<'ix>, page: &Func<'_>) -> Found<Func<'ix>> {
   const BLOCKED: u64 = 2;
   let steps = page.steps();
   let reads = steps.iter().enumerate().filter_map(|(at, step)| {
      let read = step.op.callee()?;
      let mut next = steps[at + 1..].iter();
      let mut answer = ix.isa.ret();
      let mut test = next.next()?;
      if let Some((byte, from)) = byte_of(test)
         && from == answer
      {
         answer = byte;
         test = next.next()?;
      }
      let compares = test.op
         == Op::Cmp {
            reg:   answer,
            value: BLOCKED,
         };
      compares.then_some(read)
   });
   let reads = reads.filter(|&read| ix.func(read).is_ok());
   let mut reads = reads.settled();
   if reads.len() > 1 {
      let calls = page.calls();
      reads.retain(|read| calls.iter().filter(|call| *call == read).count() > 1);
   }
   ix.func(reads.into_iter().single(READ)?)
}

fn byte_of(step: &Step) -> Option<(Reg, Reg)> {
   const AND_BYTE: u32 = 0x1200_1C00;
   let Native::Arm64(Insn::Other(word)) = step.native else {
      return None;
   };
   let reg = |from: u32| (word >> from).to_le_bytes()[0] & 31;
   (word & 0xFFFF_FC00 == AND_BYTE).then(|| (reg(0), reg(5)))
}

pub fn access_enforced<'ix>(ix: &'ix Index<'ix>) -> Found<Func<'ix>> {
   const HEAD: usize = 3;
   const LARGEST: usize = 0x40;
   #[cfg(desktop_locators)]
   if matches!(ix.isa, Isa::X86_64 { .. }) {
      return x86::enforced(ix);
   }
   let this = ix.isa.takes(0)?;
   let reads_client = |func: &Func<'_>| {
      let steps = without_stubs(ix, func.steps());
      (0..steps.len()).any(|at| reads_flag(&steps[at..], this))
   };
   let first = access_gate(ix).and_then(|gate| gate.call(0));
   if let Some(first) = first.ok().filter(reads_client) {
      return Ok(first);
   }
   let opens = |step: &Step| {
      let loads =
         matches!(step.op.loads_word(), Some((_, from)) if (from.base, from.offset) == (this, 0));
      loads || step.op.callee().is_some()
   };
   let heads = ix.heads(HEAD, |head| head.iter().any(opens));
   heads
      .filter(|func| func.size() <= LARGEST && reads_client(func))
      .one(ENFORCED)
}

fn without_stubs(ix: &Index<'_>, steps: Vec<Step>) -> Vec<Step> {
   const LONGEST_STUB: usize = 3;
   let inlined = |step: &Step| {
      let mut stub = ix.outlined(step.op.callee()?, LONGEST_STUB)?;
      let last = stub.last_mut()?;
      let Op::Jump(tail) = last.op else {
         return None;
      };
      last.op = Op::Call(tail);
      Some(stub)
   };
   let steps = steps.into_iter();
   let steps = steps.flat_map(|step| inlined(&step).unwrap_or_else(|| vec![step]));
   steps.collect()
}

fn reads_flag(steps: &[Step], this: Reg) -> bool {
   let [client, inner, call, flag, one, negate, rest @ ..] = steps else {
      return false;
   };
   let (Some((client, from)), Some((flag, at)), Some((one, 1))) =
      (client.op.loads_word(), flag.op.load(), one.op.constant())
   else {
      return false;
   };
   let reaches_in =
      matches!(inner.op, Op::Offset { reg, base, .. } if (reg, base) == (this, client));
   let negates = matches!(
      negate.native,
      Native::Arm64(Insn::Bic { rd, rn, rm, wide: false }) if (rd, rn, rm) == (this, one, flag)
   );
   (from.base, from.offset) == (this, 0)
      && (at.base, at.size) == (this, 1)
      && call.op.callee().is_some()
      && reaches_in
      && negates
      && rest.iter().take(2).any(|step| step.op == Op::Ret)
}

pub fn access_enforced_patches(ix: &Index<'_>) -> Found<Vec<CodePatch>> {
   const INSN: usize = 4;
   let func = match access_enforced(ix) {
      Ok(func) => func.start,
      Err(why) => return inlined_enforced(ix).map_err(|err| format!("{why}; {err}")),
   };
   let answer = match ix.isa {
      #[cfg(desktop_locators)]
      Isa::X86_64 { .. } => &X86_RETURN_FALSE[..],
      Isa::Aarch64 | Isa::Thumb2 => &RETURN_FALSE,
   };
   let sites = (func..).step_by(INSN).zip(answer.chunks(INSN));
   sites
      .map(|(site, code)| CodePatch::at(ix, site, code))
      .collect()
}

fn inlined_enforced(ix: &Index<'_>) -> Found<Vec<CodePatch>> {
   const LEAST_GATES: usize = 2;
   let source = ix.source("ops-surfaces/src/client_access.rs");
   let readers = ix.literal(b"-phoenix-app-access").and(&source);
   let callers = readers.iter().flat_map(Func::flat_callers);
   let users = callers.chain(source).map(|func| func.start);
   let (mut patches, mut flags, mut gates) = (Vec::new(), Vec::new(), 0);
   for func in ix.funcs(users) {
      let steps = func.steps();
      let reads_experiment = func.calls().iter().any(|&call| readers.starts_with(call));
      for (at, _) in steps
         .iter()
         .enumerate()
         .filter(|(_, step)| flow::calls(step))
      {
         if let Some((flag, patch)) = always_open(ix, &steps[at + 1..]) {
            patches.push(patch?);
            flags.push(flag);
            gates += usize::from(reads_experiment);
         }
      }
   }
   if gates < LEAST_GATES || flags.into_iter().settled().len() != 1 {
      return Err(format!(
         "client_access is inlined in {} places, {gates} before reading the experiment",
         patches.len()
      ));
   }
   Ok(patches)
}

#[cfg(desktop_locators)]
fn always_open(ix: &Index<'_>, after: &[Step]) -> Option<(isize, Found<CodePatch>)> {
   use iced_x86::Mnemonic;
   const NEAR: usize = 4;
   const NOP: [u8; 4] = [0x1F, 0x20, 0x03, 0xD5];
   let answer = ix.isa.ret();
   let flag_of = |step: &Step| {
      let ((Some((_, place)), _) | (_, Some((place, 0)))) = (step.op.load(), step.op.compares())
      else {
         return None;
      };
      ((place.base, place.size) == (answer, 1)).then_some(place.offset)
   };
   let mut near = after.iter().take(NEAR);
   let (read, flag) = loop {
      let step = near.next()?;
      if let Some(flag) = flag_of(step) {
         break (step, flag);
      }
      let goes = step.op.is_branch() || matches!(step.op, Op::Jump(_)) || flow::calls(step);
      if goes || step.sets(answer) {
         return None;
      }
   };
   let branch = near.next()?;
   let patch = match (read.op.load(), branch.native) {
      (None, Native::X86(Mnemonic::Jne)) => CodePatch::always(ix, branch),
      (
         Some((flag, _)),
         Native::Arm64(
            Insn::Cbz { rt, nonzero, .. }
            | Insn::Tbz {
               rt,
               nonzero,
               bit: 0,
               ..
            },
         ),
      ) if rt == flag => {
         if nonzero {
            CodePatch::always(ix, branch)
         } else {
            CodePatch::at(ix, branch.at, &NOP)
         }
      },
      _ => return None,
   };
   Some((flag, patch))
}

#[cfg(not(desktop_locators))]
const fn always_open(_: &Index<'_>, _: &[Step]) -> Option<(isize, Found<CodePatch>)> {
   None
}
