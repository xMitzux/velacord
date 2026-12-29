use crate::{
   Found,
   index::{
      CodeMap,
      Func,
      FuncList,
      Isa,
      Op,
      Reg,
      Step,
      Value,
   },
   one,
   only,
};

const DELETE_LABEL: &[u8] = b"DeleteDELETEdelete";
const HOVER_BAR: &[u8] = b"MessageHoverBar";
const DELETE_DIALOGS: &str = "chat/pane_delete_message.rs";
const ASK_HEAD: usize = 16;
const OPEN_PANE: u64 = 1;
const NEAR: usize = 6;
const PAIR_GAP: usize = 3;
const STACK: Reg = 4;
const FRAME: Reg = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct HoverDelete {
   pub bar_call:   usize,
   pub delete:     usize,
   pub can_delete: usize,
   pub message:    usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DeleteAsk {
   pub ask: usize,
}

pub fn hover_delete(ix: &CodeMap<'_>) -> Found<HoverDelete> {
   if ix.isa != (Isa::X86_64 { win64: true }) {
      return Err("the hover bar trash is only mapped for Windows".to_owned());
   }
   let labels = ix.literal(DELETE_LABEL);
   let render = bar_render(ix, labels.iter().map(|label| label.start).collect())?;
   let steps = render.steps();
   let (delete_base, delete) = delete_flag(&steps, &labels)?;
   let message = first_arg_load(ix, &steps, 0, 8).ok_or("the hover bar reads no message id")?;
   let wrapper = render.callers().one("hover bar wrapper")?;
   let bar_call = hookable_site(ix, wrapper.start, "hover bar")?;
   let ctor = ix
      .literal(HOVER_BAR)
      .filter(|func| twice_called(func).is_some())
      .one("hover bar props")?;
   let action_set = twice_called(&ctor).ok_or("hover bar props build no actions")?;
   let update = ix
      .func(action_set)?
      .callers()
      .filter(|func| func.start != ctor.start)
      .one("hover bar modifier update")?;
   let perms_base = perms_base(ix, &update)?;
   let (block_delete, perm) = action_delete(&ix.func(action_set)?)?;
   if delete_base == FRAME || delete < block_delete {
      return Err(format!(
         "hover bar delete flag {delete:#x} does not fit the action block {block_delete:#x}"
      ));
   }
   Ok(HoverDelete {
      bar_call,
      delete: unsigned(delete)?,
      can_delete: unsigned(perms_base + perm)?,
      message: unsigned(message)?,
   })
}

pub fn delete_ask(ix: &CodeMap<'_>) -> Found<DeleteAsk> {
   if ix.isa != (Isa::X86_64 { win64: true }) {
      return Err("the delete question is only mapped for Windows".to_owned());
   }
   let pane = ix.isa.arg(0).ok_or("no first argument")?;
   let asks = ix
      .source(DELETE_DIALOGS)
      .filter(|func| ix.call_sites(func.start).len() == 1)
      .filter(|func| {
         func.head(ASK_HEAD).iter().any(|step| {
            matches!(step.op, Op::CmpMem { base, size: 4, value: OPEN_PANE, .. } if base == pane)
         })
      });
   let ask = asks.one("the delete question")?;
   crate::locate::entry_moved(ix.image, ask.start)?;
   Ok(DeleteAsk { ask: ask.start })
}

fn bar_render<'ix>(ix: &'ix CodeMap<'_>, labels: Vec<usize>) -> Found<Func<'ix>> {
   let mut callers = labels
      .iter()
      .filter_map(|&label| ix.func(label).ok()?.callers().one("").ok())
      .map(|caller| caller.start)
      .collect::<Vec<_>>();
   callers.sort_unstable();
   let mut shared = callers
      .windows(2)
      .filter(|pair| pair[0] == pair[1])
      .map(|pair| pair[0])
      .collect::<Vec<_>>();
   shared.dedup();
   ix.func(one("hover bar render", &shared)?)
}

fn delete_flag(steps: &[Step], labels: &FuncList<'_>) -> Found<(Reg, isize)> {
   let calls = steps
      .iter()
      .enumerate()
      .filter(|(_, step)| {
         matches!(step.op, Op::Call(target) if labels.iter().any(|label| label.start == target))
      })
      .map(|(at, _)| at)
      .collect::<Vec<_>>();
   let at = one("hover bar delete button call", &calls)?;
   let (base, delete) = flag_before(steps, at).ok_or("the delete button has no flag")?;
   let next = steps[at + 1..]
      .iter()
      .position(|step| matches!(step.op, Op::Call(_)))
      .map(|disp| at + 1 + disp)
      .ok_or("nothing follows the delete button")?;
   if flag_before(steps, next) != Some((base, delete + 1)) {
      return Err(format!(
         "the more button does not follow the delete flag {delete:#x}"
      ));
   }
   Ok((base, delete))
}

fn flag_before(steps: &[Step], at: usize) -> Option<(Reg, isize)> {
   steps[at.saturating_sub(NEAR)..at]
      .iter()
      .rev()
      .find_map(|step| {
         match step.op {
            Op::Load {
               base,
               disp,
               size: 1,
               ..
            } if base != FRAME && base != STACK => Some((base, disp)),
            _ => None,
         }
      })
}

fn first_arg_load(ix: &CodeMap<'_>, steps: &[Step], arg: usize, size: u8) -> Option<isize> {
   let reg = ix.isa.arg(arg)?;
   steps.iter().find_map(|step| {
      match step.op {
         Op::Load {
            base,
            disp,
            size: loaded,
            ..
         } if base == reg && loaded == size => Some(disp),
         _ => None,
      }
   })
}

fn hookable_site(ix: &CodeMap<'_>, callee: usize, what: &str) -> Found<usize> {
   let site = only(ix.call_sites(callee), &format!("{what} call"))?;
   let caller = ix
      .function(site)
      .ok_or_else(|| format!("{what} call {site:#x} is in no function"))?;
   let hookable = caller
      .steps()
      .iter()
      .any(|step| step.at == site && super::rows::hookable(ix, step));
   if !hookable {
      return Err(format!("{what} call {site:#x} cannot be hooked"));
   }
   Ok(site)
}

fn twice_called(func: &Func<'_>) -> Option<usize> {
   let calls = func.calls();
   let mut twice = calls
      .iter()
      .copied()
      .filter(|&callee| calls.iter().filter(|&&other| other == callee).count() == 2)
      .collect::<Vec<_>>();
   crate::distinct(&mut twice);
   match twice.as_slice() {
      [only] => Some(*only),
      _ => None,
   }
}

fn perms_base(ix: &CodeMap<'_>, update: &Func<'_>) -> Found<isize> {
   let props = ix.isa.arg(0).ok_or("no first argument")?;
   update
      .steps()
      .iter()
      .find_map(|step| {
         match step.op {
            Op::Offset { reg, base, disp } if base == props && reg != base => Some(disp),
            _ => None,
         }
      })
      .ok_or_else(|| "the hover bar update takes no permissions".to_owned())
}

fn action_delete(action_set: &Func<'_>) -> Found<(isize, isize)> {
   let steps = action_set.steps();
   let stores = steps
      .iter()
      .filter_map(|step| {
         match step.op {
            Op::Store {
               value: Value::Reg(reg),
               base,
               disp,
               size: 1,
            } => Some((reg, base, disp)),
            _ => None,
         }
      })
      .collect::<Vec<_>>();
   let mut pairs = stores
      .iter()
      .enumerate()
      .filter_map(|(at, &(reg, base, disp))| {
         stores[at + 1..]
            .iter()
            .take(PAIR_GAP)
            .any(|&(other, into, next)| other == reg && into == base && next == disp + 1)
            .then_some((reg, disp))
      })
      .collect::<Vec<_>>();
   pairs.dedup();
   let [(reg, block_delete)] = pairs.as_slice() else {
      return Err(format!("hover bar action pairs: {pairs:x?}"));
   };
   let mut perms = steps
      .iter()
      .filter_map(|step| {
         match step.op {
            Op::Load {
               reg: loaded,
               base,
               disp,
               size: 1,
            } if loaded == *reg && base != FRAME && base != STACK => Some(disp),
            _ => None,
         }
      })
      .collect::<Vec<_>>();
   crate::distinct(&mut perms);
   Ok((*block_delete, one("the delete permission", &perms)?))
}

fn unsigned(disp: isize) -> Found<usize> {
   usize::try_from(disp).map_err(|_| format!("negative field offset {disp:#x}"))
}
