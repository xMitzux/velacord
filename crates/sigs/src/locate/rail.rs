use phoenix_hook::arm64::Insn;

use crate::{
   Found,
   index::{
      Index,
      Isa,
      Native,
      Op,
      Reg,
      Step,
      Value,
      flow,
   },
   locate::{
      selectable::{
         accesses,
         holders,
      },
      x86_frame,
   },
   one,
};

pub const HOME: &[u8] = b"rail-home";
pub const FOLDER: &[u8] = b"rail-folder";
pub const LIST: &[u8] = b"rail-list";
const TIP_SOURCE: &str = "tooltip_layer.rs";
const TIP_SIDE: isize = 0x80;
const TIP_BOUNDS: isize = 0x20;
const TIP_ASKED: u64 = 0x160;
const DRAG_SOURCE: &str = "rail/dnd.rs";
const LIST_SOURCE: &str = "virtual_list/state.rs";
const ENTRY_HEAD: usize = 64;
const ZONE_HEAD: usize = 40;
const ZONE_FLOATS: [Reg; 2] = [0, 1];
const fn ctrl_tail(isa: Isa) -> isize {
   if matches!(isa, Isa::Aarch64) { 9 } else { 17 }
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct List {
   pub render:    usize,
   pub field:     isize,
   pub borrow:    isize,
   pub remeasure: usize,
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct RailTips {
   pub shown: usize,
   pub moved: usize,
}

pub fn tips(ix: &Index<'_>) -> Found<RailTips> {
   let asks = ix
      .source(TIP_SOURCE)
      .iter()
      .filter(|func| {
         let touched = func
            .steps()
            .iter()
            .flat_map(|step| accesses(ix, step))
            .map(|access| (access.base, access.offset, access.size))
            .collect::<Vec<_>>();
         touched.iter().any(|&(base, offset, size)| {
            size == 1
               && touched.contains(&(base, offset + 1, 1))
               && (0..4).all(|edge| touched.contains(&(base, offset - TIP_SIDE + TIP_BOUNDS + edge * 4, 4)))
         })
      })
      .map(|func| {
         let whole = func.steps().iter().any(|step| matches!(step.op, Op::Imm { value: TIP_ASKED, .. }));
         (func.start, whole)
      })
      .collect::<Vec<_>>();
   let pick = |name: &str, whole: bool| {
      let starts = asks.iter().filter(|ask| ask.1 == whole).map(|ask| ask.0).collect::<Vec<_>>();
      one(name, &starts)
   };
   let found = RailTips {
      shown: pick("the tooltip layer's show", true)?,
      moved: pick("the tooltip layer's move", false)?,
   };
   crate::locate::entry_hookable(ix, found.shown)?;
   crate::locate::entry_hookable(ix, found.moved)?;
   Ok(found)
}

pub fn item(ix: &Index<'_>) -> Found<usize> {
   let home = loader(ix, HOME)?;
   let folder = loader(ix, FOLDER)?;
   let outlined = || {
      ix.func(folder)
         .is_ok_and(|folder| folder.callers().iter().all(|caller| caller.start == home))
   };
   if home != folder && !outlined() {
      return Err(format!(
         "Home is drawn by {home:#x} and folders by {folder:#x}"
      ));
   }
   if ix.func(home)?.callers().is_empty() {
      return Err(format!("nothing draws the server list entries {home:#x}"));
   }
   if !indexes_entries(ix, home)? {
      return Err(format!(
         "{home:#x} never looks an index up in the server list's entries"
      ));
   }
   crate::locate::entry_hookable(ix, home)?;
   Ok(home)
}

pub fn drop_zone(ix: &Index<'_>) -> Found<usize> {
   let starts = |funcs: Vec<usize>| {
      let mut funcs = funcs;
      funcs.sort_unstable();
      funcs.dedup();
      funcs
   };
   let only = |func: usize| starts(ix.func(func).map_or_else(|_| Vec::new(), |func| func.callers().iter().map(|f| f.start).collect()));
   let drag = starts(ix.source(DRAG_SOURCE).iter().map(|func| func.start).collect());
   let found = drag
      .iter()
      .copied()
      .filter(|&zone| {
         let shown = ix.func(zone).map_or_else(|_| Vec::new(), |func| func.calls());
         only(zone).len() >= 2
            && shown.iter().any(|&mark| drag.contains(&mark) && only(mark) == [zone])
      })
      .collect::<Vec<_>>();
   let found = if found.len() > 1 {
      found.into_iter().filter(|&zone| spills_floats(ix, zone)).collect()
   } else {
      found
   };
   let zone = one("the server list's drop zone", &found)?;
   crate::locate::entry_hookable(ix, zone)?;
   Ok(zone)
}

fn spills_floats(ix: &Index<'_>, zone: usize) -> bool {
   let Ok(func) = ix.func(zone) else {
      return false;
   };
   let mut spilled = Vec::new();
   for step in func.steps().iter().take(ZONE_HEAD) {
      match step.op {
         Op::VecStore { value, size: 4, .. } => spilled.push(value),
         Op::VecStorePair { values, size: 4, .. } => spilled.extend(values),
         _ => {},
      }
   }
   ZONE_FLOATS.iter().all(|float| spilled.contains(float))
}

fn indexes_entries(ix: &Index<'_>, func: usize) -> Found<bool> {
   let this = ix.isa.slot_arg(0).ok_or("no register for self")?;
   let index = ix.isa.slot_arg(1).ok_or("no register for the index")?;
   let mut head = ix.func(func)?.flat_steps();
   head.truncate(ENTRY_HEAD);
   let this = holders(ix.isa, &head, this);
   let index = holders(ix.isa, &head, index);
   let holds = |mask: u32, reg: Reg| mask & 1 << reg != 0;
   let mut fields = Vec::new();
   let mut lengths = Vec::new();
   for (at, step) in head.iter().enumerate() {
      let mut loaded = Vec::new();
      match step.op {
         Op::Load {
            reg,
            base,
            offset,
            size: 8,
         } if holds(this[at], base) => loaded.push((reg, offset)),
         Op::LoadPair {
            regs: [first, second],
            base,
            offset,
            size: 8,
         } if holds(this[at], base) => loaded.extend([(first, offset), (second, offset + 8)]),
         _ => {},
      }
      for &(reg, offset) in &loaded {
         fields.push(offset);
         let checked = until_written(&head[at + 1..], reg)
            .iter()
            .zip(&index[at + 1..])
            .any(|(next, &mask)| {
               (0..32).any(|other| holds(mask, other) && compares(ix, next, reg, other))
            });
         if checked {
            lengths.push(offset);
         }
      }
      if matches!(step.native, Native::X86(iced_x86::Mnemonic::Cmp)) {
         lengths.extend(
            accesses(ix, step)
               .into_iter()
               .filter(|access| {
                  access.size == 8
                     && holds(this[at], access.base)
                     && compared_register(ix, step).is_some_and(|reg| holds(index[at], reg))
               })
               .map(|access| access.offset),
         );
      }
   }
   Ok(lengths.iter().any(|length| fields.contains(&(length - 8))))
}

fn compared_register(ix: &Index<'_>, step: &Step) -> Option<Reg> {
   let code = ix.image.read(step.at, usize::from(step.len))?;
   let insn =
      iced_x86::Decoder::with_ip(64, code, step.at as u64, iced_x86::DecoderOptions::NONE).decode();
   [insn.op0_register(), insn.op1_register()]
      .into_iter()
      .find(|register| register.is_gpr64())
      .and_then(|register| Reg::try_from(register.number()).ok())
}

pub fn list(ix: &Index<'_>) -> Found<List> {
   let render = loader(ix, LIST)?;
   ix.func(render)?
      .callers()
      .one("the server list render's caller")?;
   let this = ix.isa.slot_arg(0).ok_or("no register for self")?;
   let first = ix.isa.arg(0).ok_or("no register for the first argument")?;
   let mut field_arg = None;
   let mut methods = Vec::new();
   flow::follow(
      ix.isa,
      &ix.func(render)?.flat_steps(),
      this,
      |step, holds| {
         match step.op {
            Op::Offset { reg, base, offset } if reg == first && holds(base) => {
               field_arg = Some(offset);
            },
            Op::Call(called) => {
               let target = through_thunk(ix, called);
               if let Some(field) = field_arg.take()
                  && let Some((borrow, ..)) = borrows(ix, target)
               {
                  methods.push((field, borrow, target));
               }
            },
            _ if flow::calls(step) || step.writes & 1 << first != 0 => field_arg = None,
            _ => {},
         }
      },
   );
   let mut fields = methods.iter().map(|m| (m.0, m.1)).collect::<Vec<_>>();
   fields.sort_unstable();
   fields.dedup();
   let (field, borrow) = one("the server list's list field", &fields)?;
   let found = ix
      .source(LIST_SOURCE)
      .iter()
      .filter(|func| {
         borrows(ix, func.start).is_some_and(|(offset, mutable, state)| {
            mutable && offset == borrow && clears(ix, &func.steps(), state)
         })
      })
      .map(|func| func.start)
      .collect::<Vec<usize>>();
   let remeasure = one("the server list's remeasure", &found)?;
   crate::locate::entry_hookable(ix, render)?;
   Ok(List {
      render,
      field,
      borrow,
      remeasure,
   })
}

fn borrows(ix: &Index<'_>, func: usize) -> Option<(isize, bool, Reg)> {
   let first = ix.isa.arg(0)?;
   let head = ix.func(func).ok()?.head(24);
   let at = head.iter().position(
      |step| matches!(step.op, Op::Load { base, offset: 0, size: 8, .. } if base == first),
   )?;
   let Op::Load { reg: state, .. } = head[at].op else {
      return None;
   };
   let rest = until_written(&head[at + 1..head.len().min(at + 6)], state);
   if let Op::CmpMem {
      base,
      offset,
      size: 8,
      value: 0,
   } = rest.first()?.op
      && base == state
      && rest.iter().any(|step| {
         step.op
            == Op::Store {
               value: Value::Imm(u64::MAX),
               base: state,
               offset,
               size: 8,
            }
      })
   {
      return Some((offset, true, state));
   }
   let count_at = rest
      .iter()
      .position(|step| matches!(step.op, Op::Load { base, size: 8, .. } if base == state))?;
   let Op::Load {
      reg: count, offset, ..
   } = rest[count_at].op
   else {
      return None;
   };
   if compared_to_max(ix, rest, count_at, count) {
      Some((offset, false, state))
   } else if taken_if_zero(&rest[count_at + 1..], count, state, offset) {
      Some((offset, true, state))
   } else {
      None
   }
}

fn taken_if_zero(steps: &[Step], count: Reg, state: Reg, offset: isize) -> bool {
   let Some((first, rest)) = steps.split_first() else {
      return false;
   };
   matches!(first.native, Native::Arm64(Insn::Cbz { rt, nonzero: true, .. }) if rt == count)
      && rest.windows(2).any(|pair| {
         matches!(pair[0].op, Op::Imm { reg, value: u64::MAX }
            if pair[1].op == Op::Store { value: Value::Reg(reg), base: state, offset, size: 8 })
      })
}

fn compared_to_max(ix: &Index<'_>, steps: &[Step], count_at: usize, count: Reg) -> bool {
   let after = until_written(&steps[count_at + 1..], count);
   after.iter().enumerate().any(|(at, cmp)| {
      let before = &steps[..count_at + 1 + at];
      before.iter().enumerate().any(|(set, step)| {
         matches!(step.op, Op::Imm { reg: max, value } if value == isize::MAX as u64
            && before[set + 1..].iter().all(|step| step.writes & 1 << max == 0)
            && compares(ix, cmp, count, max))
      })
   })
}

fn compares(ix: &Index<'_>, step: &Step, a: Reg, b: Reg) -> bool {
   use iced_x86::{
      Decoder,
      DecoderOptions,
      Mnemonic,
      Register,
   };
   let operands = match step.native {
      Native::Arm64(Insn::CmpReg { rn, rm, wide: true }) => (Some(rn), Some(rm)),
      Native::X86(Mnemonic::Cmp) => {
         let Some(code) = ix.image.read(step.at, usize::from(step.len)) else {
            return false;
         };
         let insn = Decoder::with_ip(64, code, step.at as u64, DecoderOptions::NONE).decode();
         let gpr = |register: Register| {
            let full = register.full_register();
            Some(full)
               .filter(|full| full.is_gpr64())
               .and_then(|full| Reg::try_from(full.number()).ok())
         };
         (gpr(insn.op0_register()), gpr(insn.op1_register()))
      },
      _ => return false,
   };
   operands == (Some(a), Some(b)) || operands == (Some(b), Some(a))
}

fn clears(ix: &Index<'_>, steps: &[Step], state: Reg) -> bool {
   let (Some(first), Some(table), Some(fill), Some(len)) =
      (ix.isa.arg(0), ix.isa.arg(0), ix.isa.arg(1), ix.isa.arg(2))
   else {
      return false;
   };
   let Some(borrow) = steps.iter().position(|step| {
      matches!(step.op, Op::Load { reg, base, offset: 0, size: 8 } if reg == state && base == first)
   }) else {
      return false;
   };
   let kept = |from: usize, to: usize, reg: Reg| {
      steps[from + 1..to]
         .iter()
         .all(|step| step.writes & 1 << reg == 0)
   };
   steps.iter().enumerate().skip(borrow + 1).any(|(at, step)| {
      if !matches!(step.op, Op::Imm { reg, value: 0xFF } if reg == fill) {
         return false;
      }
      let Some(call) = steps[at + 1..steps.len().min(at + 5)]
         .iter()
         .position(flow::calls)
         .map(|after| at + 1 + after)
      else {
         return false;
      };
      if steps[borrow + 1..call].iter().any(flow::calls) || !kept(borrow, call, state) {
         return false;
      }
      let from = at.saturating_sub(8).max(borrow + 1);
      let find = |want: &dyn Fn(Op) -> bool| (from..call).rev().find(|&i| want(steps[i].op));
      let Some(ctrl_at) = find(
         &|op| matches!(op, Op::Load { reg, base, size: 8, .. } if reg == table && base == state),
      ) else {
         return false;
      };
      let Op::Load { offset: ctrl, .. } = steps[ctrl_at].op else {
         return false;
      };
      let Some(len_at) = find(
         &|op| matches!(op, Op::Offset { reg, offset, .. } if reg == len && offset == ctrl_tail(ix.isa)),
      ) else {
         return false;
      };
      let Op::Offset { base: mask, .. } = steps[len_at].op else {
         return false;
      };
      let Some(mask_at) = (from..len_at).rev().find(|&i| {
         steps[i].op
            == Op::Load {
               reg:    mask,
               base:   state,
               offset: ctrl + 8,
               size:   8,
            }
      }) else {
         return false;
      };
      kept(ctrl_at, call, table)
         && kept(len_at, call, len)
         && kept(at, call, fill)
         && kept(mask_at, len_at, mask)
   })
}

fn through_thunk(ix: &Index<'_>, target: usize) -> usize {
   let Ok(func) = ix.func(target) else {
      return target;
   };
   let head = func.head(4);
   let jump = match x86_frame(ix, &head) {
      0 => head.first(),
      frame => {
         head
            .get(frame + 1)
            .filter(|_| ix.image.read(head[frame].at, 1) == Some(&[0x5D][..]))
      },
   };
   match jump.map(|step| step.op) {
      Some(Op::Jump(tail)) if !(func.start..func.end).contains(&tail) => tail,
      _ => target,
   }
}

fn until_written(steps: &[Step], reg: Reg) -> &[Step] {
   let end = steps
      .iter()
      .position(|step| flow::calls(step) || step.writes & 1 << reg != 0)
      .unwrap_or(steps.len());
   &steps[..end]
}

pub(crate) fn loader(ix: &Index<'_>, key: &[u8]) -> Found<usize> {
   let name = String::from_utf8_lossy(key);
   let mut funcs = ix
      .text(key)
      .into_iter()
      .flat_map(|at| ix.loads_of(at..at + 1))
      .map(|(site, _)| {
         ix.function(site)
            .map(|func| func.start)
            .ok_or_else(|| format!("the {name} load at {site:#x} is in no function"))
      })
      .collect::<Found<Vec<_>>>()?;
   funcs.sort_unstable();
   funcs.dedup();
   one(&format!("{name} loader"), &funcs)
}
