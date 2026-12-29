use crate::{
   Found,
   index::{
      CodeMap,
      FuncList,
      Isa,
      Op,
      Reg,
      RegSet,
      Step,
      Value,
   },
   pick::Pick,
};

const MODALS: [&[u8]; 2] = [b"connection-verify-error", b"oauth2-authorize-page"];

#[derive(
   Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub struct DismissOrder {
   pub build:      usize,
   pub register:   usize,
   pub kind:       u8,
   pub on_dismiss: usize,
}

pub fn dismiss_stack(ix: &CodeMap<'_>) -> Found<DismissOrder> {
   let stacks = ix.literal(b"mana_gpui::components::dismiss::Stacks");
   MODALS
      .iter()
      .map(|modal| {
         let sites = ix.text_uses(modal);
         sites
            .filter_map(|site| registration(ix, &stacks, site))
            .settled()
      })
      .find(|found| !found.is_empty())
      .unwrap_or_default()
      .into_iter()
      .single("User Settings' dismiss stack registration")
}

fn registration(ix: &CodeMap<'_>, stacks: &FuncList<'_>, site: usize) -> Option<DismissOrder> {
   let (name, kind) = (ix.isa.slot_arg(0)?, ix.isa.slot_arg(2)?);
   let steps = ix.function(site)?.steps();
   let named = steps
      .iter()
      .position(|step| step.at == site && step.op.address().is_some_and(|(reg, _)| reg == name))?;
   let mut calls = (named..steps.len()).filter_map(|at| Some((at, steps[at].op.callee()?)));
   let ((built_at, build), (registered_at, register)) = (calls.next()?, calls.next()?);
   let kind = steps[named..built_at]
      .iter()
      .filter_map(|step| step.op.constant())
      .rfind(|&(reg, _)| reg == kind)
      .and_then(|(_, kind)| u8::try_from(kind).ok())?;

   let config = pointer_in(&steps[..built_at], ix.isa.slot()?);
   let passed = pointer_in(&steps[built_at + 1..registered_at], ix.isa.arg(0)?);
   let same = config.is_some() && config == passed;
   if !same && !reaches(ix, register, stacks, 2) {
      return None;
   }
   let on_dismiss = closure_table(ix, build)?;
   Some(DismissOrder {
      build,
      register,
      kind,
      on_dismiss,
   })
}

fn pointer_in(steps: &[Step], reg: Reg) -> Option<(Reg, isize)> {
   match steps.iter().rfind(|step| step.sets(reg))?.op {
      Op::Offset { base, disp, .. } => Some((base, disp)),
      Op::Move { src, .. } => Some((src, 0)),
      _ => None,
   }
}

fn reaches(ix: &CodeMap<'_>, start: usize, targets: &FuncList<'_>, depth: usize) -> bool {
   let Some(func) = ix.function(start).filter(|_| depth > 0) else {
      return false;
   };
   func
      .calls()
      .into_iter()
      .any(|callee| targets.starts_with(callee) || reaches(ix, callee, targets, depth - 1))
}

fn closure_table(ix: &CodeMap<'_>, build: usize) -> Option<usize> {
   let steps = ix.function(build)?.flat_steps();
   let mut config = RegSet::of(ix.isa.slot()?);
   let mut tables = Vec::new();
   for (at, step) in steps.iter().enumerate() {
      config.pass(ix.isa, step);
      if let Some((reg, table)) = step.op.address()
         && is_put_in(ix.isa, &steps[at + 1..], reg, config)
         && is_closure(ix, table)
      {
         tables.push(table);
      }
   }
   tables.into_iter().lone()
}

fn is_put_in(isa: Isa, steps: &[Step], reg: Reg, mut config: RegSet) -> bool {
   const REACH: usize = 2;
   for step in steps.iter().take(REACH) {
      let mut words = step.op.stores().filter(|(_, place)| place.size == 8);
      if words.any(|(value, place)| value == Value::Reg(reg) && config.has(place.base)) {
         return true;
      }
      if step.sets(reg) {
         return false;
      }
      config.pass(isa, step);
   }
   false
}

fn is_closure(ix: &CodeMap<'_>, table: usize) -> bool {
   const LARGEST: usize = 0x400;
   const CALL: usize = 0x28;
   ix.vtable(table)
      .is_some_and(|closure| closure.size <= LARGEST && closure.align <= 16)
      && ix.code_at(table + CALL).is_some()
}
