use phoenix_hook::arm64::Insn;

use crate::{
   Found,
   index::{
      Body,
      Func,
      Funcs,
      Index,
      Isa,
      Native,
      Op,
      Step,
      flow::Val,
      last_write,
   },
   pick::Pick,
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
            .any(|caller| passes(caller, func.start, REPLY))
      })
      .filter_map(|func| Some((*func, jump_table(func, &func.steps())?)))
      .collect::<Vec<_>>();
   runners.sort_unstable_by_key(|(func, _)| func.start);
   runners.dedup_by_key(|(func, _)| func.start);
   let [(runner, table)] = runners.as_slice() else {
      let starts = runners
         .iter()
         .map(|(func, _)| func.start)
         .collect::<Vec<_>>();
      return Err(format!("message action runners: {starts:x?}"));
   };
   let cases = table_cases(ix, runner, *table, ACTION_CASES);
   let reply = usize::try_from(REPLY).map_err(|err| err.to_string())?;
   let case = *cases
      .get(reply)
      .ok_or("the message action runner has no reply case")?;
   let reached = reached_calls(runner, case).into_iter();
   let started_here = reached.filter(|&callee| ix.call_sites(callee).len() == 1);
   let start = started_here.agreed("the reply action's start")?;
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

struct Commands<'ix> {
   ix:      &'ix Index<'ix>,
   entries: Vec<(usize, Funcs<'ix>)>,
}

impl<'ix> Commands<'ix> {
   fn find(ix: &'ix Index<'ix>) -> Found<Self> {
      let handled = ix.source("message_command.rs");
      let around = handled.callers();
      let callers = handled.iter().chain(around.iter()).map(Func::callers);
      let callers = callers.filter_map(|callers| callers.into_iter().lone());
      let runners = ix.funcs(callers.map(|runner| runner.start));
      let shared = runners.filter(|runner| runner.callers().len() >= 2);
      let runner = shared.one("message command runner")?;
      let entries = std::iter::once(runner).chain(runner.callers());
      Ok(Self {
         ix,
         entries: entries
            .map(|entry| (entry.start, entry.flat_callers()))
            .collect(),
      })
   }

   fn callback(&self, command: u64, item: &[u8]) -> Found<(Func<'ix>, usize)> {
      let senders = self.entries.iter().flat_map(|(entry, callers)| {
         let sends = callers.iter().filter(|func| passes(func, *entry, command));
         sends.map(|func| func.start)
      });
      let callbacks = self.ix.funcs(senders).into_iter();
      let handled = callbacks.filter_map(|func| Some((func, handler(self.ix, &func).ok()?)));
      let run = handled.filter(|&(_, handler)| menu_item_runs(self.ix, item, handler));
      run.single(&format!(
         "message command {command} callback behind the menu's {} item",
         String::from_utf8_lossy(item)
      ))
   }
}

pub fn pane_commands(ix: &Index<'_>) -> Found<PaneCommands> {
   let commands = Commands::find(ix)?;
   let (replies, reply) = commands.callback(REPLY, b"reply")?;
   let (edits, edit) = commands.callback(EDIT, b"edit")?;
   let pane_type = pane_type(ix, &edits)?;
   if self::pane_type(ix, &replies)? != pane_type {
      return Err("reply and edit check different pane types".to_owned());
   }
   Ok(PaneCommands {
      reply,
      edit,
      pane_type,
   })
}

fn menu_item_runs(ix: &Index<'_>, item: &[u8], handler: usize) -> bool {
   let sites = item_sites(ix, handler);
   let mut items = sites.iter().filter_map(|(func, at)| item_id(ix, func, *at));
   items.any(|id| id == item)
}

fn item_sites<'ix>(ix: &'ix Index<'ix>, handler: usize) -> Vec<(Func<'ix>, usize)> {
   const RUN_SLOTS: [usize; 3] = [0x18, 0x20, 0x28];
   const LAYERS: usize = 3;
   const WRAPPER: usize = 0x200;
   let wraps = |func: &Func<'_>| func.size() <= WRAPPER;
   let Some(handler) = ix.function(handler) else {
      return Vec::new();
   };
   let runs = handler.callers().into_iter();
   let slots = runs.flat_map(|run| ix.image.pointers_to(run.start));
   let vtables = slots.flat_map(|slot| RUN_SLOTS.map(|at| slot.checked_sub(at)));
   let users = vtables.flatten().flat_map(|vtable| ix.uses(vtable));
   let mut layer = ix.funcs(users).filter(wraps);
   let mut sites = Vec::new();
   for _ in 0..LAYERS {
      let mut outer = Vec::new();
      for made in layer.iter() {
         let (wrappers, builders): (Vec<_>, Vec<_>) = made.callers().into_iter().partition(wraps);
         outer.extend(wrappers.iter().map(|func| func.start));
         sites.extend(builders.into_iter().flat_map(|builder| {
            let steps = builder.flat_steps().into_iter().enumerate();
            let calls = steps.filter(|(_, step)| step.op == Op::Call(made.start));
            calls.map(move |(at, _)| (builder, at))
         }));
      }
      layer = ix.funcs(outer);
   }
   sites
}

fn spelled(ix: &Index<'_>, text: Val, len: Val) -> Option<Vec<u8>> {
   let (Val::Addr(at), Val::Imm(len)) = (text, len) else {
      return None;
   };
   let text = ix.image.read(at, usize::try_from(len).ok()?)?;
   Some(text.to_vec())
}

fn straightened(func: &Func<'_>, steps: &[Step], from: usize, most: usize) -> Vec<Step> {
   let mut path = Vec::with_capacity(most);
   let mut next = from;
   for _ in 0..2 * most {
      let Some(step) = steps.get(next).filter(|_| path.len() < most) else {
         break;
      };
      next = match step.op {
         Op::Jump(target) if func.holds(target) => {
            match steps.iter().position(|step| step.at == target) {
               Some(tail) => tail,
               None => break,
            }
         },
         _ => {
            path.push(*step);
            next + 1
         },
      };
   }
   path
}

fn item_id(ix: &Index<'_>, builder: &Func<'_>, at: usize) -> Option<Vec<u8>> {
   const BEFORE: usize = 16;
   const AFTER: usize = 24;
   let steps = builder.flat_steps();
   let lead = &steps[at.saturating_sub(BEFORE)..=at];
   let ctor = lead.len() - 1;
   let mut path = lead.to_vec();
   path.extend(straightened(
      builder,
      &steps,
      at + 1,
      BEFORE + AFTER - lead.len(),
   ));
   let body = Body::new(ix, path);
   let named = || body.calls().filter(|(line, _)| line.at > ctor);
   let id = named().find_map(|(line, callee)| {
      spelled(ix, line.after_slot(1), line.after_slot(2)).or_else(|| {
         let Val::Imm(action) = line.arg(0) else {
            return None;
         };
         action_id(ix, callee, usize::try_from(action).ok()?)
      })
   });
   id.or_else(|| {
      let case = switch_case(ix, builder, steps[at].at)?;
      let ids = named().filter_map(|(_, callee)| action_id(ix, callee, case));
      ids.alike("menu item id").ok()
   })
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
                  at:    target,
                  entry: usize::from(entry),
                  base:  Some(base),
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
   let block = targets
      .iter()
      .copied()
      .filter(|&target| target <= site)
      .max()?;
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
   let body = Body::new(ix, block);
   let end = body.lines().next_back()?;
   let len = end.regs[len];
   if !matches!(len, Val::Imm(1..=LONGEST)) {
      return None;
   }
   spelled(ix, end.reg(ix.isa.ret()), len)
}

fn passes(func: &Func<'_>, shim: usize, command: u64) -> bool {
   const NEAR: usize = 6;
   let Some(reg) = func.index().isa.arg(1) else {
      return false;
   };
   let steps = func.flat_steps();
   let given = Op::Imm {
      reg,
      value: command,
   };
   steps.iter().enumerate().any(|(at, step)| {
      let near = &steps[at.saturating_sub(NEAR)..at];
      let enters = step.at == shim || step.op == Op::Call(shim);
      enters && last_write(near, reg).is_some_and(|set| near[set].op == given)
   })
}

fn pane_type(ix: &Index<'_>, callback: &Func<'_>) -> Found<[u8; 16]> {
   if ix.isa == Isa::Aarch64 {
      return built_type(ix, callback);
   }
   let read = callback.steps().into_iter().find_map(|step| {
      match step.op {
         Op::Global {
            target,
            store: false,
         } => Some(target),
         _ => None,
      }
   });
   read
      .and_then(|at| ix.bytes(at))
      .ok_or_else(|| format!("{callback:?} reads no pane type"))
}

fn handler(ix: &Index<'_>, callback: &Func<'_>) -> Found<usize> {
   const CALL_MUT: usize = 0x20;
   const MOST_ALIGN: usize = 16;
   let slots = ix.image.pointers_to(callback.start).into_iter();
   let tables = slots.filter_map(|slot| slot.checked_sub(CALL_MUT));
   let aligned = tables.filter(|&table| {
      ix.vtable(table)
         .is_some_and(|vtable| vtable.align <= MOST_ALIGN)
   });
   let table = aligned.single("pane command vtable")?;
   let makers = ix.funcs(ix.uses(table));
   Ok(makers.one("pane command handler")?.start)
}

fn built_type(ix: &Index<'_>, callback: &Func<'_>) -> Found<[u8; 16]> {
   const STUB: usize = 0x40;
   let called = callback
      .calls()
      .into_iter()
      .filter_map(|callee| ix.function(callee));
   let stubs = called.filter(|func| func.size() <= STUB);
   let steps = callback
      .flat_steps()
      .into_iter()
      .chain(stubs.flat_map(|stub| stub.steps()));
   let halves = steps.filter_map(|step| whole_number(&step)).settled();
   let pairs = halves.iter().flat_map(|low| {
      let others = halves.iter().filter(move |&high| high != low);
      others.map(move |high| u128::from(*high) << 64 | u128::from(*low))
   });
   let types = pairs.map(u128::to_le_bytes);
   types
      .filter(|id| !ix.text(id).is_empty())
      .agreed("pane type")
}

fn whole_number(step: &Step) -> Option<u64> {
   let last_part = matches!(
      step.native,
      Native::Arm64(Insn::MovK {
         shift: 48,
         wide: true,
         ..
      })
   );
   let (_, number) = step.op.constant().filter(|_| last_part)?;
   Some(number)
}
