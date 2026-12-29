use std::collections::HashMap;

use crate::{
   Found,
   index::{
      Body,
      CodeMap,
      Func,
      FuncList,
      Isa,
      Op,
      RegSet,
      Step,
      flow::Val,
   },
   locate::stack_arg,
   pick::Pick,
};

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct OptimisticDelete {
   pub sibling: DeleteHook,
   pub remover: DeleteHook,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct DeleteHook {
   pub funcs:       Vec<usize>,
   pub ids:         DeleteShape,
   pub drops_local: bool,
}

impl DeleteHook {
   fn usable(&self) -> Option<(Vec<usize>, DeleteShape)> {
      let is_usable = self.ids.takes_message() && !self.drops_local;
      is_usable.then(|| (self.funcs.clone(), self.ids))
   }
}

impl OptimisticDelete {
   #[must_use]
   pub fn hooked(&self, sibling_first: bool) -> Option<(Vec<usize>, DeleteShape)> {
      let (sibling, remover) = (self.sibling.usable(), self.remover.usable());
      if sibling_first {
         sibling.or(remover)
      } else {
         remover.or(sibling)
      }
   }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum DeleteShape {
   Array,
   Args {
      channel: u8,
      message: u8,
      sret:    bool,
   },
   NoMessage,
}

impl DeleteShape {
   #[must_use]
   pub const fn takes_message(self) -> bool {
      !matches!(self, Self::NoMessage)
   }

   fn taken_by(ix: &CodeMap<'_>, func: &Func<'_>) -> Self {
      const MOST: usize = 16;
      const IN_ARRAY: usize = 3;
      let isa = ix.isa;
      let body = Body::given(ix, func.flat_steps(), &[]);
      let mut args = [Arg::default(); MOST];
      for (index, arg) in args.iter_mut().enumerate() {
         let Some(reg) = isa.arg(index) else {
            break;
         };
         for (step, held) in body.steps.iter().zip(RegSet::along(isa, &body.steps, reg)) {
            let pointed = step.op.loads_word();
            arg.is_read |= reads(step, held);
            arg.is_pointer |=
               pointed.is_some_and(|(_, from)| from.disp == 0 && held.has(from.base));
         }
      }
      for line in body.lines() {
         let Some((_, from)) = line.op().load() else {
            continue;
         };
         let (slot, is_pointer) = match line.reg(from.base) {
            Val::Stack(at) => (at + from.disp, false),
            Val::Parked { slot, shift_by: 0 } if (from.disp, from.size) == (0, 8) => (slot, true),
            _ => continue,
         };
         if let Some(arg) = stack_arg(ix, slot).and_then(|index| args.get_mut(index)) {
            arg.is_read = true;
            arg.is_pointer |= is_pointer;
         }
      }
      let Some(slot) = isa.slot() else {
         return Self::NoMessage;
      };
      let has_own_register = isa == Isa::Aarch64;
      let out = RegSet::along(isa, &body.steps, slot);
      let sret = body.steps.iter().zip(out).any(|(step, out)| {
         if has_own_register {
            reads(step, out)
         } else {
            step.op == Op::Ret && out.has(isa.ret())
         }
      });
      let last = args.iter().rposition(|arg| arg.is_read);
      if !sret && last.is_some_and(|last| last < IN_ARRAY) {
         return Self::Array;
      }
      let Some(channel) = last.and_then(|last| last.checked_sub(2)) else {
         return Self::NoMessage;
      };
      let message = channel + 1;
      let shift = usize::from(sret && has_own_register);
      match [channel, message].map(|index| u8::try_from(index + shift)) {
         [Ok(channel_at), Ok(message_at)]
            if args[channel].is_pointer && args[message].is_pointer =>
         {
            Self::Args {
               channel: channel_at,
               message: message_at,
               sret,
            }
         },
         _ => Self::NoMessage,
      }
   }
}

#[derive(Clone, Copy, Default)]
struct Arg {
   is_read:    bool,
   is_pointer: bool,
}

fn reads(step: &Step, held: RegSet) -> bool {
   let base = step.op.base().filter(|_| step.op.vectors().is_none());
   let through = base.is_some_and(|base| held.has(base));
   let stored = step.op.stores().any(|(value, _)| held.holds(value));
   let taken = match step.op {
      Op::Move { src, .. } => held.has(src),
      Op::Cmp { reg, .. } => held.has(reg),
      _ => false,
   };
   through || stored || taken
}

fn dismisses_ephemeral(ix: &CodeMap<'_>, func: &Func<'_>) -> bool {
   const REFUSAL: &[u8] = b"not an ephemeral message";
   let callers = func.callers();
   let refuses = |caller: &Func<'_>| {
      let mut loads = caller.loads().into_iter();
      loads.any(|text| ix.image.read(text, REFUSAL.len()) == Some(REFUSAL))
   };
   !callers.is_empty() && callers.iter().all(refuses)
}

struct Handler<'ix> {
   start:   usize,
   calls:   Vec<usize>,
   callers: HashMap<usize, FuncList<'ix>>,
}

impl<'ix> Handler<'ix> {
   fn new(ix: &'ix CodeMap<'ix>, handler: &Func<'ix>) -> Self {
      const MOST_SITES: usize = 64;
      let calls = handler.calls().into_iter().settled();
      let rare = calls
         .iter()
         .filter(|&&callee| ix.call_sites(callee).len() <= MOST_SITES);
      let callers = rare.filter_map(|&callee| Some((callee, ix.func(callee).ok()?.callers())));
      Self {
         start: handler.start,
         callers: callers.collect(),
         calls,
      }
   }

   fn beside(&self, callers: usize) -> Vec<usize> {
      let shared = self.callers.values();
      let shared = shared.filter(|funcs| funcs.len() == callers && funcs.starts_with(self.start));
      let others = shared.flat_map(FuncList::starts);
      others.filter(|&start| start != self.start).settled()
   }

   fn far_beside(&self, known: &[usize]) -> Vec<usize> {
      const LEAST: usize = 3;
      let others = self.callers.values().flat_map(FuncList::starts);
      let counted = others.filter(|&start| start != self.start).tally();
      let often = counted
         .into_iter()
         .filter(|&(shared, start)| shared >= LEAST && !known.contains(&start));
      often.map(|(_, start)| start).settled()
   }

   fn deletes_beside(&self, sibling: &Func<'_>) -> Option<Vec<usize>> {
      const LEAST: usize = 3;
      let calls = sibling.calls();
      let shared = self.calls.iter().filter(|callee| calls.contains(callee));
      if shared.count() < LEAST {
         return None;
      }
      let known = calls
         .iter()
         .filter_map(|callee| Some((*callee, self.callers.get(callee)?)));
      let (remove, removing) = known
         .filter(|(_, callers)| callers.len() > 2)
         .min_by_key(|(_, callers)| callers.len())?;
      let just_before = |calls: &[usize]| {
         let until = calls.iter().position(|&callee| callee == remove)?;
         Some(calls[..until].to_vec())
      };
      let last = just_before(&calls)?.pop()?;
      let deletes = removing.iter().filter(|func| {
         let own = func.calls();
         ![self.start, sibling.start].contains(&func.start)
            && own.first() == calls.first()
            && just_before(&own).is_some_and(|before| before.contains(&last))
      });
      let deletes = deletes.map(|func| func.start).collect::<Vec<_>>();
      (!deletes.is_empty()).then_some(deletes)
   }
}

pub fn optimistic_delete<'ix>(
   ix: &'ix CodeMap<'ix>,
   handler: Func<'ix>,
) -> Found<OptimisticDelete> {
   let handler = Handler::new(ix, &handler);
   let with_deletes = |siblings: Vec<usize>| {
      let siblings = siblings.into_iter().filter_map(|start| ix.func(start).ok());
      let found = siblings.filter_map(|func| Some((func, handler.deletes_beside(&func)?)));
      found.collect::<Vec<_>>()
   };
   let closest = handler.beside(2);
   let mut found = with_deletes(closest.clone());
   if found.is_empty() {
      found = with_deletes(handler.far_beside(&closest));
   }
   if found.is_empty() {
      found = with_deletes(handler.beside(3));
      found.retain(|(sibling, _)| DeleteShape::taken_by(ix, sibling).takes_message());
   }
   let (sibling, deletes) = found.into_iter().single("optimistic delete sibling")?;
   let delete = ix.func(deletes.into_iter().single("optimistic delete")?)?;
   let deletes = copies(ix, &delete)?;
   let is_ephemeral = |func: &Func<'_>| dismisses_ephemeral(ix, func);
   Ok(OptimisticDelete {
      sibling: DeleteHook {
         funcs:       vec![sibling.start],
         ids:         DeleteShape::taken_by(ix, &sibling),
         drops_local: is_ephemeral(&sibling),
      },
      remover: DeleteHook {
         funcs:       deletes.starts(),
         ids:         DeleteShape::taken_by(ix, &delete),
         drops_local: deletes.iter().all(is_ephemeral),
      },
   })
}

fn copies<'ix>(ix: &'ix CodeMap<'ix>, delete: &Func<'_>) -> Found<FuncList<'ix>> {
   let calls = delete.calls();
   let rarest = calls
      .iter()
      .min_by_key(|&&callee| ix.call_sites(callee).len())
      .ok_or("the optimistic delete calls nothing")?;
   let is_copy = |func: &Func<'_>| {
      let own = func.calls();
      let differ = own.iter().zip(&calls).filter(|(own, call)| own != call);
      own.len() == calls.len() && differ.count() <= 1
   };
   Ok(ix.func(*rarest)?.callers().filter(is_copy))
}

pub fn optimistic_delete_of<'ix>(ix: &'ix CodeMap<'ix>) -> Found<OptimisticDelete> {
   let registry = ix.registry()?;
   let id = registry
      .id("MESSAGE_DELETE")
      .ok_or("no MESSAGE_DELETE is registered")?;
   optimistic_delete(ix, ix.func(registry.entry(id).handler)?)
}
