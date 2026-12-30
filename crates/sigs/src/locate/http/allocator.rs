use iced_x86::{
   Mnemonic,
   OpKind,
   Register,
};
use phoenix_hook::{
   arm64::{
      Insn,
      where_thunk_leads,
   },
   image::Format,
};

use super::HostHeap;
use crate::{
   Found,
   index::{
      Body,
      CodeMap,
      Func,
      Isa,
      Native,
      Op,
      Step,
      flow::{
         self,
         Val,
      },
      op,
   },
   locate::terms::gpr,
   pick::Pick,
};

const WRAPPER: usize = 0x60;
const COUNTING: usize = 0x40;

pub fn allocator_of_discord(ix: &CodeMap<'_>, alloc_or_oom: usize) -> Found<(usize, usize)> {
   const THUNK: usize = 12;
   let first_call = |func: Func<'_>, wanted: &dyn Fn(usize) -> bool| {
      let steps = func.plain_steps();
      let mut callees = steps.iter().filter_map(|step| step.op.callee());
      callees.find(|&callee| wanted(callee))
   };
   let alloc = first_call(ix.func(alloc_or_oom)?, &|callee| {
      ix.image.is_function(callee)
   })
   .ok_or("alloc_or_oom never reaches an allocator")?;
   let bounds = ix.image.ends_of_function(alloc);
   let (_, end) = bounds.ok_or("where __rust_alloc ends isn't known")?;
   let next = end + where_thunk_leads(ix.image, end).map_or(0, |_| THUNK);
   if let Some((start, end)) = ix.image.ends_of_function(next)
      && start == next
      && frees(ix, start, end)
   {
      return Ok((alloc, next));
   }
   let gate = first_call(ix.func(alloc)?, &|callee| ix.func(callee).is_ok());
   let reads = gate
      .and_then(|gate| ix.func(gate).ok())
      .map(|gate| gate.steps());
   let state = reads.iter().flatten().find_map(|step| {
      match step.op {
         Op::Global {
            target,
            store: false,
         } => Some(target),
         _ => None,
      }
   });
   let state = state.ok_or_else(|| format!("__rust_alloc at {alloc:#x} has no state to read"))?;
   let users = ix.funcs(ix.uses(state));
   let dealloc = users
      .iter()
      .filter(|func| frees(ix, func.start, func.end))
      .single("deallocator that reads the allocator state")?;
   Ok((alloc, dealloc.start))
}

pub fn frees(ix: &CodeMap<'_>, start: usize, end: usize) -> bool {
   let negates = |step: &Step| {
      let Native::Arm64(Insn::Other(word)) = step.native else {
         return false;
      };
      let from_zero = word & 0xFFE0_FFE0 == 0xCB00_03E0;
      let in_place = word & 0xFFE0_FC00 == 0xCB00_0000 && word & 0x1F == word >> 5 & 0x1F;
      from_zero || in_place && ix.image.format == Format::Pe
   };
   op::decode(ix.image, ix.isa, start, end).iter().any(negates) && lowers_count(ix, start, end)
}

fn is_atomic(ix: &CodeMap<'_>, step: &Step) -> bool {
   let locked = || ix.x86(step).is_some_and(|insn| insn.has_lock_prefix());
   matches!(step.op, Op::Atomic { .. }) || matches!(step.native, Native::X86(_)) && locked()
}

fn lowers_count(ix: &CodeMap<'_>, start: usize, end: usize) -> bool {
   let is_arm = ix.isa == Isa::Aarch64;
   let func = ix.func(start).ok().filter(|_| is_arm);
   let steps = func.map_or_else(
      || op::decode(ix.image, ix.isa, start, end),
      |func| func.plain_steps(),
   );
   steps.iter().any(|step| {
      is_atomic(ix, step) || is_arm && step.op.goes_to().is_some_and(|to| ends_atomic(ix, to))
   })
}

fn ends_atomic(ix: &CodeMap<'_>, mut target: usize) -> bool {
   const HOPS: usize = 3;
   const STUB: usize = 12;
   for _ in 0..HOPS {
      let mut next = None;
      for step in op::read_first_op(ix.image, ix.isa, target, target + STUB * 4, STUB) {
         match step.op {
            _ if is_atomic(ix, &step) => return true,
            Op::Ret => break,
            Op::Jump(tail) => {
               next = Some(tail);
               break;
            },
            _ => {},
         }
      }
      let Some(next) = next else {
         return false;
      };
      target = next;
   }
   false
}

pub(super) fn callees(ix: &CodeMap<'_>, func: &Func<'_>) -> Vec<usize> {
   let mut callees = func.calls();
   callees.retain(|&callee| ix.image.is_function(callee));
   callees
}

pub(super) fn small<'ix>(ix: &'ix CodeMap<'ix>, at: usize, largest: usize) -> Option<Func<'ix>> {
   ix.function(at).filter(|func| func.size() <= largest)
}

pub(super) fn allocator_on_x86(ix: &CodeMap<'_>, send: &Func<'_>, boxer: usize) -> HostHeap {
   let alloc = alloc_on_x86(ix, boxer);
   let free = sized_dealloc(ix, send).or_else(|| alloc.and_then(|alloc| dealloc_beside(ix, alloc)));
   if let Some((alloc, free)) = alloc.zip(free) {
      let theirs = statics(ix, free);
      if !statics(ix, alloc)
         .iter()
         .any(|shared| theirs.contains(shared))
      {
         return HostHeap::default();
      }
   }
   HostHeap { alloc, free }
}

fn alloc_on_x86(ix: &CodeMap<'_>, boxer: usize) -> Option<usize> {
   const ALIGN: Val = Val::Imm(8);
   const DEPTH: usize = 3;
   let boxer = ix.function(boxer)?;
   let inner = callees(ix, &boxer)
      .into_iter()
      .filter_map(|callee| small(ix, callee, WRAPPER));
   let mut level = Vec::new();
   for func in std::iter::once(boxer).chain(inner) {
      let body = func.body();
      let aligned = body
         .calls()
         .filter(|(line, _)| (0..2).any(|arg| line.arg(arg) == ALIGN));
      level.extend(
         aligned
            .map(|(_, callee)| callee)
            .filter(|&callee| ix.image.is_function(callee)),
      );
   }
   for _ in 0..DEPTH {
      let checked = level.iter().copied().filter(|&func| is_checked(ix, func));
      let checked = checked.settled();
      if !checked.is_empty() {
         return checked.into_iter().lone();
      }
      let wrappers = level.iter().filter_map(|&func| small(ix, func, WRAPPER));
      level = wrappers.flat_map(|func| callees(ix, &func)).settled();
   }
   None
}

fn within(ix: &CodeMap<'_>, start: usize, reach: usize) -> usize {
   let end = ix.image.ends_of_function(start).map(|(_, end)| end);
   end.unwrap_or(usize::MAX).min(start + reach)
}

fn is_checked(ix: &CodeMap<'_>, func: usize) -> bool {
   const HEAD: usize = 16;
   const LONGEST_INSN: usize = 15;
   let end = within(ix, func, COUNTING);
   let head = op::read_first_op(ix.image, ix.isa, func, end, HEAD);
   let Some(call) = head.iter().find(|step| flow::calls(step)) else {
      return false;
   };
   let behind = op::read_first_op(ix.image, ix.isa, call.end(), call.end() + LONGEST_INSN, 1);
   let test = behind.first().and_then(|step| ix.x86(step));
   test.is_some_and(|insn| {
      insn.mnemonic() == Mnemonic::Test
         && [insn.op0_register(), insn.op1_register()] == [Register::AL; 2]
   })
}

fn sized_dealloc(ix: &CodeMap<'_>, send: &Func<'_>) -> Option<usize> {
   const HELPER: usize = 0x400;
   const LEAF: usize = 0x30;
   const TAIL: usize = 8;
   let align = ix.isa.arg(2)?;
   let helpers = callees(ix, send)
      .into_iter()
      .filter_map(|callee| small(ix, callee, HELPER));
   let steps = helpers.flat_map(|helper| helper.steps());
   let mut leaves = steps
      .filter_map(|step| step.op.callee())
      .filter(|&leaf| ix.image.is_made_of_code(leaf));
   leaves.find_map(|leaf| {
      let mut frees_bytes = None;
      for step in op::decode(ix.image, ix.isa, leaf, leaf + LEAF) {
         match step.op {
            Op::Imm { reg, value: 1 } if reg == align => frees_bytes = Some(step.end() + TAIL),
            Op::Jump(dealloc)
               if frees_bytes.is_some_and(|end| step.at < end)
                  && ix.image.is_function(dealloc)
                  && lowers_count(ix, dealloc, dealloc + COUNTING) =>
            {
               return Some(dealloc);
            },
            _ => {},
         }
      }
      None
   })
}

fn dealloc_beside(ix: &CodeMap<'_>, alloc: usize) -> Option<usize> {
   const LONGEST_INSN: usize = 15;
   let this = ix.isa.arg(0)?;
   let passes = |site: usize| {
      let step = op::read_first_op(ix.image, ix.isa, site, site + LONGEST_INSN, 1);
      let address = step.first().and_then(|step| step.op.address());
      address.is_some_and(|(reg, _)| reg == this)
   };
   let sites = statics(ix, alloc)
      .into_iter()
      .flat_map(|shared| ix.uses(shared));
   let users = sites
      .filter(|&site| passes(site))
      .filter_map(|site| Some(ix.image.ends_of_function(site)?.0));
   let mut found = users.settled();
   found.retain(|&func| {
      func != alloc && !is_checked(ix, func) && lowers_count(ix, func, func + COUNTING)
   });
   if found.len() > 1 {
      found.retain(|&func| frees_given_size(ix, func));
   }
   found.into_iter().lone()
}

fn frees_given_size(ix: &CodeMap<'_>, func: usize) -> bool {
   let Some((func, size)) = small(ix, func, WRAPPER).zip(ix.isa.arg(1)) else {
      return false;
   };
   let body = Body::given(ix, func.steps(), &[(size, 0)]);
   let subtracts = |insn: &iced_x86::Instruction| {
      insn.has_lock_prefix()
         && insn.mnemonic() == Mnemonic::Sub
         && insn.op1_kind() == OpKind::Register
         && insn.op1_register().is_gpr64()
   };
   body.lines().any(|line| {
      let insn = ix.x86(line.step).filter(subtracts);
      let by = insn.and_then(|insn| gpr(insn.op1_register()));
      by.is_some_and(|by| line.reg(by).given() == Some(0))
   })
}

fn statics(ix: &CodeMap<'_>, shim: usize) -> Vec<usize> {
   let end = within(ix, shim, WRAPPER);
   let steps = op::decode(ix.image, ix.isa, shim, end);
   let addresses = steps.iter().filter_map(|step| step.op.address());
   let passed = addresses.filter(|&(reg, _)| ix.isa.arg(0) == Some(reg));
   passed.map(|(_, address)| address).collect()
}
