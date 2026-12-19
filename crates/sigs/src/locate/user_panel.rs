use crate::{
   Found,
   index::{
      Index,
      Isa,
      Op,
      Reg,
      Step,
      Value,
      flow::{
         self,
         Val,
         walk,
      },
   },
   locate::stack_arity,
};

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct UserPanel {
   pub render:       usize,
   pub wrap:         usize,
   pub wrapper:      usize,
   pub args:         usize,
   pub anchor:       String,
   pub account_pair: bool,
}

const ANCHOR: &[u8] = b"user-panels";
const ACCOUNT_PAIR: &[u8] = b"account-input-pair";
const MOST_ARGS: usize = 8;
const ANCHOR_MAX: usize = 32;

pub fn user_panels(ix: &Index<'_>, div_id: usize) -> Found<UserPanel> {
   let candidates = ix.literal(ANCHOR);
   let mut fits = Vec::new();
   let mut misses = Vec::new();
   for render in candidates.iter() {
      match fit(ix, render, div_id) {
         Ok(found) => fits.push(found),
         Err(err) => misses.push(err),
      }
   }
   match &mut fits[..] {
      [found] => {
         found.account_pair = account_pair(ix, div_id);
         Ok(found.clone())
      },
      [] if misses.is_empty() => Err("no function mentions user-panels".to_owned()),
      [] => Err(misses.join("; ")),
      _ => Err(format!("{} user panel renders fit, not 1", fits.len())),
   }
}

fn fit(ix: &Index<'_>, render: &crate::index::Func<'_>, div_id: usize) -> Found<UserPanel> {
   let count = render.callers().iter().count();
   if count != 1 {
      return Err(format!("user panel render {render:?} has {count} callers, not 1"));
   }
   let steps = render.flat_steps();
   let (wrap, target) =
      wrap_call(ix.isa, &steps).map_err(|err| format!("user panel render {render:?}: {err}"))?;
   let wrapper = render
      .through_outlined(target)
      .ok_or_else(|| format!("the wrap call at {wrap:#x} reaches no function"))?;
   let anchor = anchor(ix, &steps, div_id)
      .map_err(|err| format!("user panel render {render:?}: {err}"))?;
   let args = args(ix, render).map_err(|err| format!("user panel render {render:?}: {err}"))?;
   Ok(UserPanel {
      render: render.start,
      wrap,
      wrapper,
      args,
      anchor,
      account_pair: true,
   })
}

fn anchor(ix: &Index<'_>, steps: &[Step], div_id: usize) -> Found<String> {
   let (Some(id_arg), Some(len_arg)) = (ix.isa.slot_arg(1), ix.isa.slot_arg(2)) else {
      return Err("no argument registers".to_owned());
   };
   let mut ids = Vec::new();
   walk(ix.isa, steps, |_, step, regs| {
      if let Op::Call(callee) = step.op
         && callee == div_id
         && let Val::Addr(text) = regs[usize::from(id_arg)]
         && let Val::Imm(len) = regs[usize::from(len_arg)]
         && let Ok(len) = usize::try_from(len)
         && (ANCHOR.len()..=ANCHOR_MAX).contains(&len)
         && let Some(bytes) = ix.image.read(text, len)
         && bytes.starts_with(ANCHOR)
         && bytes.iter().all(|byte| byte.is_ascii_lowercase() || *byte == b'-')
         && let Ok(id) = std::str::from_utf8(bytes)
         && !ids.iter().any(|known| known == id)
      {
         ids.push(id.to_owned());
      }
   });
   match &ids[..] {
      [id] => Ok(id.clone()),
      _ => Err(format!("{} Div::id calls name the panel stack, not 1", ids.len())),
   }
}

fn args(ix: &Index<'_>, render: &crate::index::Func<'_>) -> Found<usize> {
   const STACK_ARGS: isize = 0x20;
   if ix.isa != (Isa::X86_64 { win64: true }) {
      return Ok(5);
   }
   let arity = stack_arity(ix, render).ok_or("the render reads no stack argument")?;
   if !(5..=MOST_ARGS).contains(&arity) {
      return Err(format!("the render takes {arity} arguments, not 5 to {MOST_ARGS}"));
   }
   let [site] = ix.call_sites(render.start)[..] else {
      return Err("the render has no single call site".to_owned());
   };
   let caller = ix
      .function(site)
      .ok_or_else(|| format!("the call at {site:#x} is in no function"))?;
   let steps = caller.steps();
   let at = steps
      .iter()
      .position(|step| step.at == site)
      .ok_or_else(|| format!("no step at the call {site:#x}"))?;
   let from = steps[..at]
      .iter()
      .rposition(|step| matches!(step.op, Op::Call(_)))
      .map_or(0, |call| call + 1);
   let mut slots = Vec::new();
   for (index, step) in steps[from..at].iter().enumerate() {
      if let Op::Store {
         value: Value::Reg(reg),
         base,
         offset,
         size: 8,
      } = step.op
         && base == ix.isa.sp()
         && offset >= STACK_ARGS
         && !slots.iter().any(|&(known, _)| known == offset)
      {
         slots.push((offset, (from + index, reg)));
      }
   }
   slots.sort_unstable_by_key(|&(offset, _)| offset);
   let in_order = slots
      .iter()
      .enumerate()
      .all(|(n, &(offset, _))| offset == STACK_ARGS + 8 * n as isize);
   if !in_order || slots.len() + 4 != arity {
      return Err(format!(
         "the caller passes {} stack arguments, the render reads {arity}",
         slots.len() + 4
      ));
   }
   let Some(&(_, (store, reg))) = slots.last() else {
      return Err("the caller passes no stack argument".to_owned());
   };
   let writes = |range: &[Step]| {
      range
         .iter()
         .filter(|step| step.writes & 1 << reg != 0 && step.op != Op::Other)
         .map(|step| step.op)
         .collect::<Vec<_>>()
   };
   let loaded = match writes(&steps[from..store])[..] {
      [.., last] => Some(last),
      [] => {
         match writes(&steps[..from])[..] {
            [only] => Some(only),
            _ => None,
         }
      },
   };
   match loaded {
      Some(Op::Load {
         offset: 0,
         size: 8,
         ..
      }) => Ok(arity),
      _ => Err("the last render argument is not read out of the context".to_owned()),
   }
}

fn account_pair(ix: &Index<'_>, div_id: usize) -> bool {
   let (Some(id_arg), Some(len_arg)) = (ix.isa.slot_arg(1), ix.isa.slot_arg(2)) else {
      return true;
   };
   let mut named = false;
   for hit in ix.text(ACCOUNT_PAIR) {
      for func in ix.loaders(hit..hit + 1).iter() {
         walk(ix.isa, &func.flat_steps(), |_, step, regs| {
            named |= step.op == Op::Call(div_id)
               && regs[usize::from(id_arg)] == Val::Addr(hit)
               && regs[usize::from(len_arg)] == Val::Imm(ACCOUNT_PAIR.len() as u64);
         });
      }
   }
   named
}

const RBP: Reg = 5;
const PROLOGUE: usize = 1024;
const CALL_LENS: [u8; 2] = [5, 6];
const SETUP: usize = 16;

fn wrap_call(isa: Isa, steps: &[Step]) -> Result<(usize, usize), String> {
   let (Some(slot_reg), Some(div_reg), Some(rc_reg)) =
      (isa.slot(), isa.slot_arg(0), isa.slot_arg(1))
   else {
      return Err("no argument registers".to_owned());
   };
   let prologue = &steps[..steps.len().min(PROLOGUE)];
   let sp_copy = prologue.iter().find_map(|step| {
      match step.op {
         Op::Move { dst, src } if src == isa.sp() && isa == Isa::Aarch64 => Some(dst),
         _ => None,
      }
   });
   let mut saves = Vec::new();
   flow::follow(isa, prologue, slot_reg, |step, holds| {
      if let Op::Store {
         value: Value::Reg(reg),
         base,
         offset,
         size: 8,
      } = step.op
         && holds(reg)
         && (base == isa.sp()
            || Some(base) == sp_copy
            || isa == (Isa::X86_64 { win64: true }) && base == RBP)
      {
         saves.push((base, offset));
      }
   });
   let [(frame, slot)] = saves[..] else {
      return Err(format!("{} saves of the return slot, not 1", saves.len()));
   };
   let setup = |at: usize| {
      let from = at.saturating_sub(SETUP);
      let after = steps[from..at]
         .iter()
         .rposition(|step| matches!(step.op, Op::Call(_)))
         .map_or(from, |call| from + call + 1);
      &steps[after..at]
   };
   let last_write = |steps: &[Step], reg: Reg| {
      steps
         .iter()
         .rposition(|step| step.writes & 1 << reg != 0)
         .map(|at| (at, steps[at].op))
   };
   let framed = |steps: &[Step], reg: Reg| {
      let mut steps = steps;
      loop {
         match last_write(steps, reg) {
            Some((_, Op::Offset { base, .. })) if base == frame => return true,
            Some((at, Op::Offset { base, .. })) if base == reg => steps = &steps[..at],
            _ => return false,
         }
      }
   };
   let local = |before: &[Step], setup: &[Step], reg: Reg| {
      match last_write(setup, reg).map(|(_, op)| op) {
         Some(Op::Move { src, .. }) if isa.caller_saved() & 1 << src == 0 => framed(before, src),
         _ => framed(setup, reg),
      }
   };
   let reloads = |before: &[Step], setup: &[Step], reg: Reg| {
      let reload = |reg| {
         Op::Load {
            reg,
            base: frame,
            offset: slot,
            size: 8,
         }
      };
      match last_write(setup, reg).map(|(_, op)| op) {
         Some(op) if op == reload(reg) => true,
         Some(Op::Move { src, .. }) if isa == Isa::Aarch64 || isa.caller_saved() & 1 << src == 0 => {
            last_write(before, src).map(|(_, op)| op) == Some(reload(src))
         },
         _ => false,
      }
   };
   let sites = steps
      .iter()
      .enumerate()
      .filter(|&(at, call)| {
         let setup = setup(at);
         matches!(call.op, Op::Call(_))
            && (isa == Isa::Aarch64 || CALL_LENS.contains(&call.len))
            && reloads(&steps[..at], setup, slot_reg)
            && local(&steps[..at], setup, div_reg)
            && local(&steps[..at], setup, rc_reg)
      })
      .filter_map(|(_, call)| {
         match call.op {
            Op::Call(target) => Some((call.at, target)),
            _ => None,
         }
      })
      .collect::<Vec<_>>();
   match sites[..] {
      [site] => Ok(site),
      _ => Err(format!("{} wrap calls, not 1", sites.len())),
   }
}
