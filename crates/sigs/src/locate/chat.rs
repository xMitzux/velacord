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
const ACTIONS_SOURCE: &str = "discord-desktop-app-api/src/chat.rs";
const ACTION_CALLERS: usize = 8;
const ACTION_CASES: usize = 64;
const CASE_STEPS: usize = 0x200;

pub fn reply_start(ix: &Index<'_>) -> Found<usize> {
   let mut runners = ix
      .source(ACTIONS_SOURCE)
      .iter()
      .filter(|func| func.callers().iter().count() >= ACTION_CALLERS)
      .filter(|func| {
         func
            .callers()
            .iter()
            .any(|caller| passes(ix, caller, func.start, REPLY))
      })
      .filter_map(|func| Some((*func, jump_table(func, &func.steps())?)))
      .collect::<Vec<_>>();
   runners.sort_unstable_by_key(|(func, _)| func.start);
   runners.dedup_by_key(|(func, _)| func.start);
   let [(runner, table)] = runners.as_slice() else {
      let starts = runners.iter().map(|(func, _)| func.start).collect::<Vec<_>>();
      return Err(format!("message action runners: {starts:x?}"));
   };
   let cases = table_cases(ix, runner, *table, ACTION_CASES);
   let reply = usize::try_from(REPLY).map_err(|err| err.to_string())?;
   let case = *cases
      .get(reply)
      .ok_or("the message action runner has no reply case")?;
   let mut starts = reached_calls(runner, case)
      .into_iter()
      .filter(|&callee| ix.call_sites(callee).len() == 1)
      .collect::<Vec<_>>();
   starts.sort_unstable();
   starts.dedup();
   let start = one("the reply action's start", &starts)?;
   crate::locate::entry_hookable(ix, start)?;
   Ok(start)
}

fn reached_calls(func: &Func<'_>, from: usize) -> Vec<usize> {
   let steps = func.steps();
   let mut open = vec![from];
   let mut seen = Vec::new();
   let mut calls = Vec::new();
   let mut walked = 0;
   while let Some(at) = open.pop() {
      if seen.contains(&at) {
         continue;
      }
      seen.push(at);
      let Some(mut index) = steps.iter().position(|step| step.at == at) else {
         continue;
      };
      while let Some(step) = steps.get(index) {
         walked += 1;
         if walked > CASE_STEPS {
            return calls;
         }
         match step.op {
            Op::Call(callee) => calls.push(callee),
            Op::Branch(target) if (func.start..func.end).contains(&target) => open.push(target),
            Op::Jump(target) if (func.start..func.end).contains(&target) => {
               open.push(target);
               break;
            },
            Op::Jump(_) | Op::Ret => break,
            _ => {},
         }
         index += 1;
      }
   }
   calls
}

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
   let named = path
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
      });
   if named.is_some() {
      return named;
   }
   let case = switch_case(ix, builder, steps[at].at)?;
   let mut ids = path[ctor + 1..]
      .iter()
      .filter_map(|step| {
         match step.op {
            Op::Call(callee) => action_id(ix, callee, case),
            _ => None,
         }
      })
      .collect::<Vec<_>>();
   ids.dedup();
   match ids.as_slice() {
      [id] => Some(id.clone()),
      _ => None,
   }
}

#[derive(Clone, Copy)]
struct JumpTable {
   at:    usize,
   entry: usize,
   base:  Option<usize>,
}

fn jump_table(func: &Func<'_>, steps: &[Step]) -> Option<JumpTable> {
   const REACH: usize = 3;
   steps.iter().enumerate().find_map(|(at, step)| {
      let Op::Addr { reg, target } = step.op else {
         return None;
      };
      let ahead = steps[at + 1..].iter().take(REACH);
      let mut held = true;
      for (index, step) in ahead.enumerate() {
         match step.op {
            Op::LoadIndexed {
               base,
               scale: 4,
               size: 4,
               ..
            } if held && base == reg => {
               return Some(JumpTable {
                  at:    target,
                  entry: 4,
                  base:  None,
               });
            },
            Op::LoadIndexed {
               base,
               scale,
               size: entry @ (1 | 2),
               ..
            } if held && base == reg && scale == entry => {
               let near = at.saturating_sub(REACH)..(at + 2 + index + REACH).min(steps.len());
               let mut bases = steps[near].iter().filter_map(|step| {
                  match step.op {
                     Op::Addr {
                        reg: other,
                        target: base,
                     } if other != reg && (func.start..func.end).contains(&base) => Some(base),
                     _ => None,
                  }
               });
               let base = bases.next()?;
               return bases.next().is_none().then_some(JumpTable {
                  at: target,
                  entry: usize::from(entry),
                  base: Some(base),
               });
            },
            _ => {},
         }
         if step.writes & (1 << reg) != 0 {
            held = false;
         }
      }
      None
   })
}

fn table_cases(ix: &Index<'_>, func: &Func<'_>, table: JumpTable, cases: usize) -> Vec<usize> {
   let mut targets = Vec::new();
   for index in 0..cases {
      let Some(bytes) = ix.image.read(table.at + table.entry * index, table.entry) else {
         break;
      };
      let target = match (table.base, bytes) {
         (None, &[a, b, c, d]) => {
            isize::try_from(i32::from_le_bytes([a, b, c, d]))
               .ok()
               .and_then(|offset| table.at.checked_add_signed(offset))
         },
         (Some(base), &[low]) => Some(base + 4 * usize::from(low)),
         (Some(base), &[low, high]) => {
            Some(base + 4 * usize::from(u16::from_le_bytes([low, high])))
         },
         _ => None,
      };
      let Some(target) = target.filter(|target| (func.start..func.end).contains(target)) else {
         break;
      };
      targets.push(target);
   }
   targets
}

fn switch_case(ix: &Index<'_>, builder: &Func<'_>, site: usize) -> Option<usize> {
   const CASES: usize = 256;
   if ix.isa == Isa::Thumb2 {
      return None;
   }
   let steps = builder.steps();
   let table = jump_table(builder, &steps)?;
   let targets = table_cases(ix, builder, table, CASES);
   let block = targets.iter().copied().filter(|&target| target <= site).max()?;
   let open = steps
      .iter()
      .filter(|step| (block..site).contains(&step.at))
      .all(|step| !matches!(step.op, Op::Jump(_) | Op::Ret));
   let cases = targets
      .iter()
      .enumerate()
      .filter(|&(_, &target)| target == block)
      .map(|(case, _)| case)
      .collect::<Vec<_>>();
   match cases.as_slice() {
      [case] if open => Some(*case),
      _ => None,
   }
}

fn action_id(ix: &Index<'_>, func: usize, number: usize) -> Option<Vec<u8>> {
   const CASES: usize = 256;
   const LONGEST: u64 = 64;
   const SPAN: usize = 8;
   let len = match ix.isa {
      Isa::Aarch64 => 1,
      Isa::Thumb2 => return None,
      _ => 2,
   };
   let func = ix.function(func)?;
   let table = jump_table(&func, &func.steps())?;
   if number >= CASES {
      return None;
   }
   let case = *table_cases(ix, &func, table, number + 1).get(number)?;
   let mut block = Vec::new();
   let mut from = case;
   let mut jumps = 0;
   loop {
      let decoded = crate::index::op::decode(ix.image, ix.isa, from, func.end);
      let end = decoded
         .iter()
         .take(SPAN)
         .position(|step| matches!(step.op, Op::Ret | Op::Jump(_)))?;
      block.extend_from_slice(&decoded[..=end]);
      match decoded[end].op {
         Op::Jump(target) if jumps == 0 && (func.start..func.end).contains(&target) => {
            block.pop();
            from = target;
            jumps += 1;
         },
         _ => break,
      }
   }
   let ret = block.len() - 1;
   let regs = crate::locate::regs_of(ix, &block);
   let (Val::Addr(text), Val::Imm(size @ 1..=LONGEST)) =
      (regs[ret][usize::from(ix.isa.ret())], regs[ret][len])
   else {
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
