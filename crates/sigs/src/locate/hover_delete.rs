use crate::{
   Found,
   index::{
      Func,
      Funcs,
      Index,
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
const PERMS_HEAD: usize = 32;
const AUTHOR_HEAD: usize = 4;
const NO_USER: u64 = 2;
const CONTEXT_FIELD: isize = 0x1000;
const STACK: Reg = 4;
const FRAME: Reg = 5;
const CMP_STORE: u8 = 0x39;
const CMP_LEN: u8 = 4;
const DISP8: u8 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct HoverDelete {
   pub bar_call:   usize,
   pub props_call: usize,
   pub delete:     usize,
   pub can_delete: usize,
   pub message:    usize,
   pub author:     usize,
   pub author_id:  usize,
   pub signed_in:  usize,
   pub me:         usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DeleteAsk {
   pub ask: usize,
}

pub fn hover_delete(ix: &Index<'_>) -> Found<HoverDelete> {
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
   let (perms, signed_in, me) = permissions(ix, &ctor)?;
   let (author, author_id) = author_check(ix, &perms)?;
   let props_call = hookable_site(ix, ctor.start, "hover bar props")?;
   Ok(HoverDelete {
      bar_call,
      props_call,
      delete: unsigned(delete)?,
      can_delete: unsigned(perms_base + perm)?,
      message: unsigned(message)?,
      author: unsigned(author)?,
      author_id: unsigned(author_id)?,
      signed_in: unsigned(signed_in)?,
      me: unsigned(me)?,
   })
}

pub fn delete_ask(ix: &Index<'_>) -> Found<DeleteAsk> {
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

fn bar_render<'ix>(ix: &'ix Index<'_>, labels: Vec<usize>) -> Found<Func<'ix>> {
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

fn delete_flag(steps: &[Step], labels: &Funcs<'_>) -> Found<(Reg, isize)> {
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
      .map(|offset| at + 1 + offset)
      .ok_or("nothing follows the delete button")?;
   if flag_before(steps, next) != Some((base, delete + 1)) {
      return Err(format!("the more button does not follow the delete flag {delete:#x}"));
   }
   Ok((base, delete))
}

fn flag_before(steps: &[Step], at: usize) -> Option<(Reg, isize)> {
   steps[at.saturating_sub(NEAR)..at]
      .iter()
      .rev()
      .find_map(|step| match step.op {
         Op::Load {
            base,
            offset,
            size: 1,
            ..
         } if base != FRAME && base != STACK => Some((base, offset)),
         _ => None,
      })
}

fn first_arg_load(ix: &Index<'_>, steps: &[Step], arg: usize, size: u8) -> Option<isize> {
   let reg = ix.isa.arg(arg)?;
   steps.iter().find_map(|step| match step.op {
      Op::Load {
         base,
         offset,
         size: loaded,
         ..
      } if base == reg && loaded == size => Some(offset),
      _ => None,
   })
}

fn hookable_site(ix: &Index<'_>, callee: usize, what: &str) -> Found<usize> {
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
   twice.sort_unstable();
   twice.dedup();
   match twice.as_slice() {
      [only] => Some(*only),
      _ => None,
   }
}

fn perms_base(ix: &Index<'_>, update: &Func<'_>) -> Found<isize> {
   let props = ix.isa.arg(0).ok_or("no first argument")?;
   update
      .steps()
      .iter()
      .find_map(|step| match step.op {
         Op::Offset { reg, base, offset } if base == props && reg != base => Some(offset),
         _ => None,
      })
      .ok_or_else(|| "the hover bar update takes no permissions".to_owned())
}

fn action_delete(action_set: &Func<'_>) -> Found<(isize, isize)> {
   let steps = action_set.steps();
   let stores = steps
      .iter()
      .filter_map(|step| match step.op {
         Op::Store {
            value: Value::Reg(reg),
            base,
            offset,
            size: 1,
         } => Some((reg, base, offset)),
         _ => None,
      })
      .collect::<Vec<_>>();
   let mut pairs = stores
      .iter()
      .enumerate()
      .filter_map(|(at, &(reg, base, offset))| {
         stores[at + 1..]
            .iter()
            .take(PAIR_GAP)
            .any(|&(other, into, next)| other == reg && into == base && next == offset + 1)
            .then_some((reg, offset))
      })
      .collect::<Vec<_>>();
   pairs.dedup();
   let [(reg, block_delete)] = pairs.as_slice() else {
      return Err(format!("hover bar action pairs: {pairs:x?}"));
   };
   let mut perms = steps
      .iter()
      .filter_map(|step| match step.op {
         Op::Load {
            reg: loaded,
            base,
            offset,
            size: 1,
         } if loaded == *reg && base != FRAME && base != STACK => Some(offset),
         _ => None,
      })
      .collect::<Vec<_>>();
   perms.sort_unstable();
   perms.dedup();
   Ok((*block_delete, one("the delete permission", &perms)?))
}

fn permissions<'ix>(ix: &'ix Index<'_>, ctor: &Func<'_>) -> Found<(Func<'ix>, isize, isize)> {
   let context = ix.isa.arg(1).ok_or("no second argument")?;
   let mut found = ctor
      .calls()
      .into_iter()
      .filter_map(|callee| {
         let func = ix.func(callee).ok()?;
         let head = func.head(PERMS_HEAD);
         let gate = head.iter().position(|step| {
            matches!(step.op, Op::CmpMem { base, size: 4, value: NO_USER, .. } if base == context)
         })?;
         let Op::CmpMem {
            offset: signed_in, ..
         } = head[gate].op
         else {
            return None;
         };
         let me = head[gate..].iter().find_map(|step| match step.op {
            Op::Load {
               offset, size: 8, ..
            } if offset >= CONTEXT_FIELD => Some(offset),
            _ => None,
         })?;
         Some((func, signed_in, me))
      })
      .collect::<Vec<_>>();
   found.sort_unstable_by_key(|(func, ..)| func.start);
   found.dedup_by_key(|(func, ..)| func.start);
   match found.as_slice() {
      [only] => Ok(*only),
      _ => Err(format!("message permission checks: {}", found.len())),
   }
}

fn author_check(ix: &Index<'_>, perms: &Func<'_>) -> Found<(isize, isize)> {
   let message = ix.isa.arg(0).ok_or("no first argument")?;
   let mut checks = perms
      .calls()
      .into_iter()
      .filter_map(|callee| {
         let head = ix.func(callee).ok()?.head(AUTHOR_HEAD);
         let [load, set, compare, branch] = head.as_slice() else {
            return None;
         };
         let Op::Load {
            reg,
            base,
            offset,
            size: 8,
         } = load.op
         else {
            return None;
         };
         let sets_true = matches!(set.op, Op::Imm { value: 1, .. });
         if base != message || !sets_true || !matches!(branch.op, Op::Branch(_)) {
            return None;
         }
         Some((callee, offset, compared_field(ix, compare, reg)?))
      })
      .collect::<Vec<_>>();
   checks.sort_unstable();
   checks.dedup();
   match checks.as_slice() {
      [(_, author, id)] => Ok((*author, *id)),
      _ => Err(format!("message author checks: {checks:x?}")),
   }
}

fn compared_field(ix: &Index<'_>, step: &Step, reg: Reg) -> Option<isize> {
   if step.len != CMP_LEN {
      return None;
   }
   let [rex, opcode, modrm, disp] = ix.image.read(step.at, usize::from(CMP_LEN))? else {
      return None;
   };
   let base = (rex & 1) << 3 | modrm & 7;
   let mode = modrm >> 6;
   (*opcode == CMP_STORE && mode == DISP8 && base == reg)
      .then(|| isize::from(i8::from_le_bytes([*disp])))
}

fn unsigned(offset: isize) -> Found<usize> {
   usize::try_from(offset).map_err(|_| format!("negative field offset {offset:#x}"))
}
