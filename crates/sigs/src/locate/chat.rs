use phoenix_hook::arm64::Insn;

use crate::{
   Found,
   index::{
      Func,
      Index,
      Isa,
      Native,
      Op,
      Step,
      flow::Val,
   },
   one,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PaneCommands {
   pub reply:     usize,
   pub edit:      usize,
   pub pane_type: [u8; 16],
}

const REPLY: u64 = 0;
const EDIT: u64 = 1;

pub fn pane_commands(ix: &Index<'_>) -> Found<PaneCommands> {
   let mut runner = ix
      .source("message_command.rs")
      .iter()
      .flat_map(|func| {
         let callers = func.callers().iter().copied().collect::<Vec<_>>();
         std::iter::once(*func).chain(callers)
      })
      .filter_map(|func| func.callers().one("").ok())
      .filter(|runner| runner.callers().iter().count() >= 2)
      .collect::<Vec<_>>();
   runner.sort_unstable_by_key(|func| func.start);
   runner.dedup_by_key(|func| func.start);
   let [runner] = runner.as_slice() else {
      return Err(format!("message command runners: {runner:?}"));
   };
   let entries = std::iter::once(*runner)
      .chain(runner.callers().iter().copied())
      .map(|entry| (entry.start, entry.flat_callers()))
      .collect::<Vec<_>>();
   let callback = |command, id: &[u8]| {
      let mut found = entries
         .iter()
         .flat_map(|(entry, callers)| {
            callers
               .iter()
               .filter(|func| passes(ix, func, *entry, command))
               .copied()
         })
         .collect::<Vec<Func<'_>>>();
      found.sort_unstable_by_key(|func| func.start);
      found.dedup_by_key(|func| func.start);
      let run = found
         .iter()
         .filter_map(|func| Some((*func, handler(ix, func).ok()?)))
         .filter(|&(_, handler)| menu_item_runs(ix, id, handler))
         .collect::<Vec<_>>();
      match run.as_slice() {
         [only] => Ok(*only),
         _ => {
            Err(format!(
               "the menu's {:?} item runs {} of the message command {command} callbacks {found:?}",
               String::from_utf8_lossy(id),
               run.len()
            ))
         },
      }
   };
   let (reply_callback, reply) = callback(REPLY, b"reply")?;
   let (edit_callback, edit) = callback(EDIT, b"edit")?;
   let pane_type = pane_type(ix, &edit_callback)?;
   if pane_type != self::pane_type(ix, &reply_callback)? {
      return Err("reply and edit check different pane types".to_owned());
   }
   Ok(PaneCommands {
      reply,
      edit,
      pane_type,
   })
}

fn menu_item_runs(ix: &Index<'_>, id: &[u8], handler: usize) -> bool {
   item_sites(ix, handler)
      .iter()
      .any(|(builder, at)| item_id(ix, builder, *at).as_deref() == Some(id))
}

fn item_sites<'ix>(ix: &'ix Index<'_>, handler: usize) -> Vec<(Func<'ix>, usize)> {
   const SLOTS: [usize; 3] = [0x18, 0x20, 0x28];
   const DEPTH: usize = 3;
   const SMALL: usize = 0x200;
   let Some(handler) = ix.function(handler) else {
      return Vec::new();
   };
   let mut level = handler
      .callers()
      .iter()
      .flat_map(|call| ix.image.pointers_to(call.start))
      .flat_map(|slot| SLOTS.iter().filter_map(move |&at| slot.checked_sub(at)))
      .flat_map(|vtable| {
         ix.loaders(vtable..vtable + 1)
            .iter()
            .copied()
            .collect::<Vec<_>>()
      })
      .filter(|loader| loader.size() <= SMALL)
      .collect::<Vec<_>>();
   let mut sites = Vec::new();
   for _ in 0..DEPTH {
      let mut next = Vec::new();
      for func in &level {
         for caller in func.callers().iter() {
            if caller.size() <= SMALL {
               next.push(*caller);
               continue;
            }
            let steps = caller.flat_steps();
            sites.extend(
               steps
                  .iter()
                  .enumerate()
                  .filter(|(_, step)| step.op == Op::Call(func.start))
                  .map(|(at, _)| (*caller, at)),
            );
         }
      }
      next.sort_unstable_by_key(|func| func.start);
      next.dedup_by_key(|func| func.start);
      level = next;
   }
   sites.sort_unstable_by_key(|(func, at)| (func.start, *at));
   sites.dedup_by_key(|(func, at)| (func.start, *at));
   sites
}

fn item_id(ix: &Index<'_>, builder: &Func<'_>, at: usize) -> Option<Vec<u8>> {
   const BEFORE: usize = 16;
   const AFTER: usize = 24;
   let (value, len) = (ix.isa.slot_arg(1)?, ix.isa.slot_arg(2)?);
   let action = ix.isa.arg(0)?;
   let steps = builder.flat_steps();
   let mut path = steps[at.saturating_sub(BEFORE)..=at].to_vec();
   let mut next = at + 1;
   while path.len() < BEFORE + AFTER {
      let Some(step) = steps.get(next) else {
         break;
      };
      match step.op {
         Op::Jump(target) if (builder.start..builder.end).contains(&target) => {
            let Some(tail) = steps.iter().position(|step| step.at == target) else {
               break;
            };
            next = tail;
         },
         _ => {
            path.push(*step);
            next += 1;
         },
      }
   }
   let ctor = path.iter().position(|step| step.at == steps[at].at)?;
   let regs = crate::locate::regs_of(ix, &path);
   path
      .iter()
      .enumerate()
      .skip(ctor + 1)
      .find_map(|(index, step)| {
         let Op::Call(callee) = step.op else {
            return None;
         };
         if let (Val::Addr(text), Val::Imm(size)) = (
            regs[index][usize::from(value)],
            regs[index][usize::from(len)],
         ) {
            return ix
               .image
               .read(text, usize::try_from(size).ok()?)
               .map(<[u8]>::to_vec);
         }
         match regs[index][usize::from(action)] {
            Val::Imm(number) => action_id(ix, callee, usize::try_from(number).ok()?),
            _ => None,
         }
      })
}

fn action_id(ix: &Index<'_>, func: usize, number: usize) -> Option<Vec<u8>> {
   const CASES: usize = 256;
   const LONGEST: u64 = 64;
   if !matches!(ix.isa, Isa::X86_64 { .. }) {
      return None;
   }
   let func = ix.function(func)?;
   let steps = func.steps();
   let table = steps.iter().enumerate().find_map(|(at, step)| {
      let Op::Addr { reg, target } = step.op else {
         return None;
      };
      steps[at + 1..]
         .iter()
         .take(3)
         .any(|step| {
            matches!(step.op, Op::LoadIndexed { base, scale: 4, size: 4, .. } if base == reg)
         })
         .then_some(target)
   })?;
   if number >= CASES {
      return None;
   }
   let mut case = None;
   for index in 0..=number {
      let offset = i32::from_le_bytes(ix.image.read(table + 4 * index, 4)?.try_into().ok()?);
      let target = table.checked_add_signed(isize::try_from(offset).ok()?)?;
      if !(func.start..func.end).contains(&target) {
         return None;
      }
      case = Some(target);
   }
   let block = crate::index::op::decode(ix.image, ix.isa, case?, func.end);
   let ret = block
      .iter()
      .take(8)
      .position(|step| matches!(step.op, Op::Ret | Op::Jump(_)))?;
   let regs = crate::locate::regs_of(ix, &block[..=ret]);
   let (Val::Addr(text), Val::Imm(size @ 1..=LONGEST)) = (regs[ret][0], regs[ret][2]) else {
      return None;
   };
   ix.image
      .read(text, usize::try_from(size).ok()?)
      .map(<[u8]>::to_vec)
}

fn passes(ix: &Index<'_>, func: &Func<'_>, shim: usize, command: u64) -> bool {
   let Some(arg) = ix.isa.arg(1) else {
      return false;
   };
   let steps = func.flat_steps();
   steps.iter().enumerate().any(|(at, step)| {
      (step.op == Op::Call(shim) || step.at == shim)
         && steps[..at].iter().rev().take(6).find_map(|step| {
            match step.op {
               Op::Imm { reg, value } if reg == arg => Some(value == command),
               _ if step.writes & (1 << arg) != 0 => Some(false),
               _ => None,
            }
         }) == Some(true)
   })
}

fn pane_type(ix: &Index<'_>, callback: &Func<'_>) -> Found<[u8; 16]> {
   if ix.isa == Isa::Aarch64 {
      return built_type(ix, callback);
   }
   let target = callback
      .steps()
      .iter()
      .find_map(|step| {
         match step.op {
            Op::Global {
               target,
               store: false,
            } => Some(target),
            _ => None,
         }
      })
      .ok_or("pane command callback reads no type")?;
   ix.image
      .read(target, 16)
      .and_then(|bytes| bytes.try_into().ok())
      .ok_or_else(|| "pane type unreadable".to_owned())
}

fn handler(ix: &Index<'_>, callback: &Func<'_>) -> Found<usize> {
   const CALL_MUT: usize = 0x20;
   let vtables = ix
      .image
      .pointers_to(callback.start)
      .into_iter()
      .filter_map(|slot| slot.checked_sub(CALL_MUT))
      .filter(|&vtable| {
         ix.image
            .read_usize(vtable + 0x10)
            .is_some_and(|align| align.is_power_of_two() && align <= 16)
      })
      .collect::<Vec<_>>();
   let vtable = match vtables.as_slice() {
      [vtable] => *vtable,
      vtables => return Err(format!("pane command vtables: {vtables:x?}")),
   };
   ix.loaders(vtable..vtable + 1)
      .one("pane command handler")
      .map(|func| func.start)
}

fn built_type(ix: &Index<'_>, callback: &Func<'_>) -> Found<[u8; 16]> {
   const STUB: usize = 0x40;
   let stubs = callback
      .calls()
      .into_iter()
      .filter_map(|callee| ix.function(callee))
      .filter(|stub| stub.size() <= STUB)
      .map(|stub| stub.steps());
   let mut halves = Vec::new();
   for steps in std::iter::once(callback.flat_steps()).chain(stubs) {
      halves.extend(moved_halves(&steps));
   }
   let mut types = Vec::new();
   for &low in &halves {
      for &high in halves.iter().filter(|&&high| high != low) {
         let mut bytes = [0; 16];
         bytes[..8].copy_from_slice(&low.to_le_bytes());
         bytes[8..].copy_from_slice(&high.to_le_bytes());
         if !ix.text(&bytes).is_empty() {
            types.push(bytes);
         }
      }
   }
   types.sort_unstable();
   types.dedup();
   one("pane type", &types)
}

fn moved_halves(steps: &[Step]) -> Vec<u64> {
   let mut regs = [(0u64, 0u8); 32];
   let mut halves = Vec::new();
   for step in steps {
      match step.native {
         Native::Arm64(Insn::MovZ {
            rd,
            imm,
            wide: true,
         }) => regs[usize::from(rd)] = (imm, 1),
         Native::Arm64(Insn::MovK {
            rd,
            imm,
            shift,
            wide: true,
         }) => {
            let (value, set) = &mut regs[usize::from(rd)];
            *value = *value & !(0xFFFF << shift) | u64::from(imm) << shift;
            *set += 1;
            if *set == 4 {
               halves.push(*value);
            }
         },
         _ => {
            for (reg, slot) in regs.iter_mut().enumerate() {
               if step.writes & 1 << reg != 0 {
                  *slot = (0, 0);
               }
            }
         },
      }
   }
   halves
}
