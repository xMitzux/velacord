use crate::{
   Found,
   index::{
      CodeMap,
      Func,
      FuncList,
      Op,
      Place,
      Step,
      Value,
   },
   pick::Pick,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PendingDelete {
   pub record:    usize,
   pub remove:    Option<usize>,
   pub announced: Option<Announced>,
}

#[derive(
   Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub struct Announced {
   pub remove: usize,
   pub notify: usize,
   pub event:  u64,
}

pub fn pending_delete(ix: &CodeMap<'_>) -> Found<PendingDelete> {
   let record = record(ix)?;
   let removals = Removals::beside(ix, &record)?;
   let (remove, announced) = removals.locate()?;
   Ok(PendingDelete {
      record: record.start,
      remove,
      announced,
   })
}

fn record<'ix>(ix: &'ix CodeMap<'ix>) -> Found<Func<'ix>> {
   let saves = ix.literal(b"pending message actions");
   let (save, load) = who_uses_key(ix)
      .into_iter()
      .partition::<Vec<_>, _>(|func| saves.starts_with(func.start));
   let save = save.into_iter().single("save of the pending actions")?;
   let load = load.into_iter().single("load of the pending actions")?;
   let both = load.plain_callers().and(&save.plain_callers());
   let starts = both.starts();
   let routed = ix.source("http/src/endpoints.rs");
   let records = both.filter(|func| {
      let callers = func.plain_callers().starts();
      let nested = func.calls().into_iter().chain(callers.iter().copied());
      callers.iter().any(|&caller| routed.starts_with(caller))
         && !nested.into_iter().any(|other| starts.contains(&other))
   });
   records.one("keeping an action that waits")
}

fn who_uses_key<'ix>(ix: &'ix CodeMap<'ix>) -> FuncList<'ix> {
   const KEY: &[u8] = b"libdiscord.pending_message_actions";
   let sites = ix.text(KEY).into_iter().flat_map(|text| {
      let slots = ix.words_above(text);
      let slots = slots.filter(move |slot| (slot.ptr, slot.len) == (text, KEY.len()));
      let slots = slots.map(|slot| slot.slot);
      std::iter::once(text)
         .chain(slots)
         .flat_map(|at| ix.uses(at))
   });
   ix.funcs(sites)
}

struct Removals<'ix> {
   ix:       &'ix CodeMap<'ix>,
   replay:   usize,
   replayed: Vec<usize>,
   steps:    Vec<usize>,
   messages: FuncList<'ix>,
}

impl<'ix> Removals<'ix> {
   fn beside(ix: &'ix CodeMap<'ix>, record: &Func<'_>) -> Found<Self> {
      let replay = ix
         .literal(b"a pending message edit or delete was refused")
         .one("running an action that waited")?;
      let recorders = record.plain_callers();
      Ok(Self {
         ix,
         replay: replay.start,
         replayed: replay.calls(),
         steps: recorders.iter().flat_map(Func::calls).settled(),
         messages: ix.source("client/src/ops/messages.rs"),
      })
   }

   fn locate(&self) -> Found<(Option<usize>, Option<Announced>)> {
      let shared = self.shared().settled();
      if !shared.is_empty() {
         let remove = shared
            .into_iter()
            .single("taking out a deletion that waited")?;
         return Ok((Some(remove), None));
      }
      let copied = self.copied();
      if !copied.is_empty() {
         let (remove, announced) = copied.into_iter().agreed("copied pending delete removal")?;
         return Ok((Some(remove), Some(announced)));
      }
      let inlined = self.steps.iter().filter_map(|&step| self.inlined(step));
      let announced = inlined.agreed("announced pending delete removal")?;
      Ok((None, Some(announced)))
   }

   fn is_removal(&self, func: usize) -> bool {
      self.replayed.contains(&func) && self.messages.starts_with(func)
   }

   fn shared(&self) -> impl Iterator<Item = usize> {
      let steps = self
         .steps
         .iter()
         .filter_map(|&step| self.ix.func(step).ok());
      let callees = steps.flat_map(|step| step.calls());
      callees.filter(|&callee| {
         let users = self.ix.func(callee).map(|func| func.callers().starts());
         let mut users = users.unwrap_or_default();
         let all = users.len();
         users.retain(|&user| user != self.replay);
         self.is_removal(callee)
            && all == 2
            && matches!(users[..], [other] if self.steps.contains(&other))
      })
   }

   fn copied(&self) -> Vec<(usize, Announced)> {
      let mut copied = Vec::new();
      for &inner in self.replayed.iter().filter(|&&func| self.is_removal(func)) {
         let Ok(func) = self.ix.func(inner) else {
            continue;
         };
         if func
            .callers()
            .iter()
            .any(|caller| caller.start != self.replay)
         {
            continue;
         }
         for &outer in self
            .steps
            .iter()
            .filter(|&&func| func != inner && self.is_removal(func))
         {
            copied.extend(self.copy(&func, outer).map(|announced| (inner, announced)));
         }
      }
      copied
   }

   fn copy(&self, inner: &Func<'_>, outer: usize) -> Option<Announced> {
      let (inner, steps) = (straight(inner)?, straight(&self.ix.func(outer).ok()?)?);
      let pairs = inner.iter().zip(&steps);
      let same = pairs.take_while(|(left, right)| {
         (left.op, left.writes, left.len) == (right.op, right.writes, right.len)
      });
      let same = same.count();
      let calls = steps[..same]
         .iter()
         .filter(|step| step.op.callee().is_some());
      if calls.count() < 2 || !leaves(&inner[same..]) {
         return None;
      }
      self.notified(outer, &steps, same)
   }

   fn inlined(&self, step: usize) -> Option<Announced> {
      const MOST: usize = 0x200;
      if !self.messages.starts_with(step) || self.replayed.contains(&step) {
         return None;
      }
      let func = self.ix.func(step).ok().filter(|func| func.size() <= MOST)?;
      let steps = straight(&func)?;
      let calls = (0..steps.len()).filter_map(|at| Some((at, steps[at].op.callee()?)));
      let calls = calls.collect::<Vec<_>>();
      let [_, .., (before, _), _] = calls[..] else {
         return None;
      };
      let replayed = calls
         .iter()
         .all(|(_, callee)| self.replayed.contains(callee));
      replayed.then(|| self.notified(step, &steps, before + 1))?
   }

   fn notified(&self, remove: usize, steps: &[Step], split: usize) -> Option<Announced> {
      let (same, rest) = steps.split_at(split);
      let call = rest.iter().position(|step| step.op.callee().is_some())?;
      let (setup, after) = rest.split_at(call);
      if !leaves(&after[1..]) {
         return None;
      }
      let (first, second) = (self.ix.isa.arg(0)?, self.ix.isa.arg(1)?);
      let (saved, store) = same.iter().enumerate().find_map(|(at, step)| {
         match step.op {
            Op::Move { dst, src } if src == first => Some((at, dst)),
            _ => None,
         }
      })?;
      let (mut tag, mut event, mut passed, mut hands_store) = (None, None, None, false);
      for step in setup {
         match step.op {
            Op::Imm { reg, value } => tag = Some((Value::Reg(reg), value)),
            Op::Store {
               value,
               base,
               disp,
               size: 8,
            } if event.is_none() && base != store => {
               let (_, number) = tag.filter(|&(reg, _)| reg == value)?;
               event = Some((Place::word(base, disp), number));
            },
            Op::Offset { reg, base, disp } if reg == second => {
               passed = Some(Place::word(base, disp));
            },
            Op::Move { dst, src } if (dst, src) == (first, store) => hands_store = true,
            _ => return None,
         }
      }
      let (place, event) = event?;
      let mut later = same[saved + 1..].iter().chain(setup);
      let kept = later.all(|step| !step.sets(store));
      (hands_store && kept && passed == Some(place)).then_some(Announced {
         remove,
         notify: after[0].op.callee()?,
         event,
      })
   }
}

fn straight(func: &Func<'_>) -> Option<Vec<Step>> {
   let mut steps = func.steps();
   steps.truncate(steps.iter().position(|step| step.op == Op::Ret)?);
   Some(steps)
}

fn leaves(steps: &[Step]) -> bool {
   steps.iter().all(|step| {
      let goes = step.op.goes_to().is_some() || step.op.is_branch();
      !goes && step.op.stores().next().is_none()
   })
}
