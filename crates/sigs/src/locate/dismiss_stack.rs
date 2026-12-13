use crate::{
   Found,
   index::{
      Funcs,
      Index,
      Op,
      Step,
      op::Value,
   },
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DismissStack {
   pub build:      usize,
   pub register:   usize,
   pub kind:       u8,
   pub on_dismiss: usize,
}

const MODALS: [&[u8]; 2] = [b"connection-verify-error", b"oauth2-authorize-page"];
const STACKS: &[u8] = b"mana_gpui::components::dismiss::Stacks";
const CLOSURE_CAP: usize = 0x400;
const CALL: usize = 0x28;

pub fn dismiss_stack(ix: &Index<'_>) -> Found<DismissStack> {
   let (name_arg, kind_arg, out_reg, config_reg) = (
      ix.isa.slot_arg(0).ok_or("no name argument register")?,
      ix.isa.slot_arg(2).ok_or("no kind argument register")?,
      ix.isa.slot().ok_or("no return slot register")?,
      ix.isa.arg(0).ok_or("no config argument register")?,
   );
   let registrars = ix.literal(STACKS);
   let registrations = |modal: &[u8]| {
      let mut found = Vec::new();
      for name in ix.text(modal) {
         for (site, _) in ix.loads_of(name..name + 1) {
            let Some(func) = ix.function(site) else {
               continue;
            };
            let steps = func.steps();
            let Some(at) = steps.iter().position(|step| {
               step.at == site && matches!(step.op, Op::Addr { reg, .. } if reg == name_arg)
            }) else {
               continue;
            };
            let mut kind = None;
            let mut calls = Vec::new();
            let mut configs = Vec::new();
            let mut config = None;
            for (index, step) in steps.iter().enumerate() {
               if let Op::Call(callee) = step.op
                  && index >= at
               {
                  calls.push(callee);
                  configs.push(config.take());
                  if calls.len() == 2 {
                     break;
                  }
                  continue;
               }
               let reg = if calls.is_empty() {
                  out_reg
               } else {
                  config_reg
               };
               if step.writes & 1 << reg != 0 {
                  config = match step.op {
                     Op::Offset { base, offset, .. } => Some((base, offset)),
                     Op::Move { src, .. } => Some((src, 0)),
                     _ => None,
                  };
               }
               if index >= at
                  && calls.is_empty()
                  && let Op::Imm { reg, value } = step.op
                  && reg == kind_arg
               {
                  kind = u8::try_from(value).ok();
               }
            }
            let (Some(kind), [build, register]) = (kind, calls.as_slice()) else {
               continue;
            };
            let passes = matches!(configs[..], [Some(filled), Some(passed)] if filled == passed);
            if !passes && !reaches(ix, *register, &registrars, 2) {
               continue;
            }
            if let Some(on_dismiss) = on_dismiss_vtable(ix, *build) {
               found.push(DismissStack {
                  build: *build,
                  register: *register,
                  kind,
                  on_dismiss,
               });
            }
         }
      }
      found
   };
   let mut found = MODALS
      .into_iter()
      .map(registrations)
      .find(|found| !found.is_empty())
      .unwrap_or_default();
   found.sort_unstable_by_key(|stack| stack.build);
   found.dedup();
   crate::one("User Settings' dismiss stack registration", &found)
}

fn reaches(ix: &Index<'_>, func: usize, targets: &Funcs<'_>, depth: usize) -> bool {
   depth > 0
      && ix.function(func).is_some_and(|func| {
         func.calls().iter().any(|&callee| {
            targets.iter().any(|target| target.start == callee)
               || reaches(ix, callee, targets, depth - 1)
         })
      })
}

fn on_dismiss_vtable(ix: &Index<'_>, build: usize) -> Option<usize> {
   let build = ix.function(build)?;
   let steps = build.flat_steps();
   let caller_saved = ix.isa.caller_saved();
   let mut config = 1u32 << ix.isa.slot()?;
   let mut vtables = Vec::new();
   for (at, step) in steps.iter().enumerate() {
      match step.op {
         Op::Addr { reg, target } => {
            let mut held = config & !(1 << reg);
            let stored = steps[at + 1..].iter().take(2).find_map(|next| {
               let config = held;
               held = follow(held, next, caller_saved);
               let stores = match next.op {
                  Op::Store {
                     value: Value::Reg(value),
                     base,
                     size: 8,
                     ..
                  } => value == reg && config & (1 << base) != 0,
                  Op::StorePair {
                     values,
                     base,
                     size: 8,
                     ..
                  } => values.contains(&reg) && config & (1 << base) != 0,
                  _ => false,
               };
               (stores || next.writes & (1 << reg) != 0).then_some(stores)
            }) == Some(true);
            if stored && is_vtable(ix, target) {
               vtables.push(target);
            }
            config &= !(1 << reg);
         },
         _ => config = follow(config, step, caller_saved),
      }
   }
   match vtables.as_slice() {
      [only] => Some(*only),
      _ => None,
   }
}

const fn follow(config: u32, step: &Step, caller_saved: u32) -> u32 {
   match step.op {
      Op::Move { dst, src } if config & (1 << src) != 0 => config | 1 << dst,
      Op::Call(_) => config & !(step.writes | caller_saved),
      _ => config & !step.writes,
   }
}

fn is_vtable(ix: &Index<'_>, vtable: usize) -> bool {
   let size = ix.image.read_usize(vtable + 8);
   let align = ix.image.read_usize(vtable + 16);
   size.is_some_and(|size| size <= CLOSURE_CAP)
      && align.is_some_and(|align| align.is_power_of_two() && align <= 16)
      && ix
         .image
         .read_usize(vtable + CALL)
         .is_some_and(|call| ix.image.is_code(call))
}
