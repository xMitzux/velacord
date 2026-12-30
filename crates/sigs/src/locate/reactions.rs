use crate::{
   Found,
   index::{
      Body,
      CodeMap,
      Func,
      Isa,
      Op,
      Place,
      Step,
      Value,
   },
   locate::arguments_on_stack,
   pick::Pick,
};

pub const SHIPPED: u8 = 3;
const TAKEN: u64 = SHIPPED as u64;

pub fn takes_quick_reaction(ix: &CodeMap<'_>) -> Found<usize> {
   let called = |source: &str| {
      let source = ix.source(source);
      source.iter().flat_map(Func::calls).settled()
   };
   let deeper = |callees: Vec<usize>| {
      let funcs = callees
         .into_iter()
         .filter_map(|callee| ix.func(callee).ok());
      funcs.flat_map(|func| func.calls()).settled()
   };
   let takes = |callees: Vec<usize>| {
      let funcs = callees
         .into_iter()
         .filter_map(|callee| ix.func(callee).ok());
      funcs
         .filter_map(|func| where_it_takes(ix, &func))
         .collect::<Vec<_>>()
   };
   let places: [&dyn Fn() -> Vec<usize>; 3] = [
      &|| called("chat/list.rs"),
      &|| deeper(called("chat/state.rs")),
      &|| called("chat/modal.rs"),
   ];
   let found = places.into_iter().map(|callees| takes(callees()));
   let found = found.into_iter().find(|found| !found.is_empty());
   found
      .into_iter()
      .flatten()
      .single("taking a quick reaction")
}

const MOVZ: u32 = 0x5280_0000;
const MOVZ_VALUE: u32 = 0xFFFF << 5;

#[must_use]
pub fn count(isa: Isa, code: [u8; 4]) -> Option<u8> {
   let word = u32::from_le_bytes(code);
   let value = match isa {
      Isa::Aarch64 if word & 0x7FE0_0000 == MOVZ => (word & MOVZ_VALUE) >> 5,
      Isa::Aarch64 => return None,
      _ => word,
   };
   u8::try_from(value).ok()
}

#[must_use]
pub fn with_count(isa: Isa, code: [u8; 4], count: u8) -> [u8; 4] {
   let count = u32::from(count);
   let word = match isa {
      Isa::Aarch64 => u32::from_le_bytes(code) & !MOVZ_VALUE | count << 5,
      _ => count,
   };
   word.to_le_bytes()
}

fn where_it_takes(ix: &CodeMap<'_>, func: &Func<'_>) -> Option<usize> {
   const REACH: usize = 10;
   let steps = func.steps();
   let tests = steps
      .windows(2)
      .filter(|pair| matches!(pair[0].op, Op::Cmp { value: TAKEN, .. }) && pair[1].op.is_branch());
   tests.lone()?;
   let takes = (0..steps.len()).filter_map(|at| {
      let from = at.saturating_sub(REACH);
      let near = &steps[from..steps.len().min(at + REACH)];
      take_code(ix.isa, near, at - from)
   });
   let take = takes.lone()?;
   (count(ix.isa, ix.bytes(take)?) == Some(SHIPPED)).then_some(take)
}

fn take_code(isa: Isa, near: &[Step], at: usize) -> Option<usize> {
   let (store, code) = match near[at].op {
      Op::Store {
         value: Value::Imm(TAKEN),
         ..
      } => (at, near[at].end() - 4),
      Op::Imm { reg, value: TAKEN } => {
         let mut later = near.iter().enumerate().skip(at + 1);
         let stores = |step: &Step| {
            let last = step.op.stores().last();
            last.is_some_and(|(value, _)| value == Value::Reg(reg))
         };
         let (store, step) = later.find(|(_, step)| stores(step) || step.sets(reg))?;
         (stores(step).then_some(store)?, near[at].at)
      },
      _ => return None,
   };
   let (_, field) = near[store]
      .op
      .stores()
      .last()
      .filter(|(_, place)| place.size == 8)?;
   let start = passed_start(isa, near, store, field)?;
   let own = |step: &Step| {
      let (_, place) = step.op.stores().next()?;
      (place.base == field.base).then_some(place.disp)
   };
   let before = near[..at].iter().rev().map_while(own).collect::<Vec<_>>();
   let inside = before.iter().all(|disp| (start..field.disp).contains(disp));
   let mut own = before
      .into_iter()
      .chain(near[at..store].iter().filter_map(own));
   (inside && own.any(|disp| disp == start)).then_some(code)
}

fn passed_start(isa: Isa, near: &[Step], store: usize, field: Place) -> Option<isize> {
   let taker = isa.slot_arg(0)?;
   let after = near[store..]
      .iter()
      .position(|step| step.op.callee().is_some())?;
   let call = store + after;
   if near[store + 1..call]
      .iter()
      .any(|step| step.sets(field.base))
   {
      return None;
   }
   let start = if field.base == taker {
      0
   } else {
      let mut before = near[..call].iter().rev();
      match before.find(|step| step.sets(taker))?.op {
         Op::Offset { reg, base, disp } if reg == taker && base == field.base => disp,
         _ => return None,
      }
   };
   (start < field.disp).then_some(start)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ReactionCheck {
   pub poll:  usize,
   pub state: isize,
   pub burst: isize,
}

pub fn reaction_checks(ix: &CodeMap<'_>) -> Found<Vec<ReactionCheck>> {
   let futures = ix.spelled(b"super reactions need Nitro");
   let polls = futures.iter().filter_map(|func| polls_reaction(ix, func));
   let polls = polls.collect::<Vec<_>>();
   if polls.is_empty() {
      return Err("whether a reaction is a burst is never read".to_owned());
   }
   Ok(polls)
}

fn polls_reaction(ix: &CodeMap<'_>, func: &Func<'_>) -> Option<ReactionCheck> {
   const HEAD: usize = 32;
   let body = Body::given(ix, func.plain_steps(), &[(ix.isa.slot_arg(0)?, 0)]);
   let bases = body.from_given();
   let ops = || body.steps.iter().map(|step| step.op).zip(&bases);

   let leaves = |op: Op| op.goes_to().is_some() || op.is_branch() || op == Op::Ret;
   let head = ops().take(HEAD).take_while(|&(op, _)| !leaves(op));
   let state = head
      .filter_map(|(op, base)| Some((op.load()?.1, (*base)?)))
      .find(|(place, _)| place.size == 1)
      .map(|(place, base)| base + place.disp)?;

   let fields = || ops().filter_map(|(op, base)| Some((op, (*base)?)));
   let covers = |base: isize, place: Place| {
      let start = base + place.disp;
      start..start + isize::from(place.size)
   };
   let is_read = |byte: isize| {
      fields().any(|(op, base)| {
         let read = match op {
            Op::Load {
               base: reg,
               disp,
               size: size @ 1..=2,
               ..
            }
            | Op::CmpMem {
               base: reg,
               disp,
               size: size @ 1,
               ..
            }
            | Op::TestMem {
               base: reg,
               disp,
               size: size @ 1,
               ..
            } => {
               Place {
                  base: reg,
                  disp,
                  size,
               }
            },
            _ => return false,
         };
         covers(base, read).contains(&byte)
      })
   };
   let burst = state + 1;
   let mut written =
      fields().flat_map(|(op, base)| op.stores().map(move |(_, place)| covers(base, place)));
   let is_written = written.any(|bytes| bytes.start < burst + 2 && burst < bytes.end);
   (is_read(burst) && is_read(burst + 1) && !is_written).then_some(ReactionCheck {
      poll: func.start,
      state,
      burst,
   })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SuperEntry {
   pub entry:       usize,
   pub has_reacted: usize,
}

pub fn super_entry(ix: &CodeMap<'_>, polls: &[ReactionCheck]) -> Found<SuperEntry> {
   let pane = ix.source("chat/pane_reactions.rs");
   let colors = ix.source("burst_colors.rs");
   let entries = pane.iter().filter(|func| {
      let fetches = func
         .calls()
         .iter()
         .any(|&callee| colors.starts_with(callee));
      fetches && takes_eight(ix, func)
   });
   let entry = entries.single("a reaction in a pane")?.start;

   let [mut queries, mut checks] = [const { Vec::new() }; 2];
   for poll in polls {
      let poll = ix.func(poll.poll)?;
      let callees = poll
         .calls()
         .into_iter()
         .filter_map(|callee| ix.func(callee).ok());
      queries.extend(callees.flat_map(|callee| callee.calls()));
      let is_check = |&callee: &usize| {
         let func = ix.func(callee).ok().filter(|func| func.start != poll.start);
         func.is_some_and(|func| checks_burst(ix, &func, &queries))
      };
      let tasks = poll.callers().and(&pane);
      checks.extend(tasks.iter().flat_map(Func::calls).filter(is_check));
   }
   let has_reacted = checks.into_iter().agreed("has-reacted check")?;
   Ok(SuperEntry { entry, has_reacted })
}

fn takes_eight(ix: &CodeMap<'_>, func: &Func<'_>) -> bool {
   const ARGS: usize = 8;
   let fits_registers = || ix.isa.arg(ARGS - 1).is_some();
   arguments_on_stack(ix, func).map_or_else(fits_registers, |args| args == ARGS)
}

fn checks_burst(ix: &CodeMap<'_>, func: &Func<'_>, queries: &[usize]) -> bool {
   const LARGEST: usize = 0x100;
   const KEY: [isize; 2] = [0, 8];
   const BURST: isize = 0x18;
   let Some(args) = ix.isa.arg(1).filter(|_| func.size() <= LARGEST) else {
      return false;
   };
   let steps = func.steps();
   let word = |disp: isize| {
      let mut loads = steps.iter().flat_map(|step| step.op.loads());
      let found = loads.find(|&(_, place)| place == Place::word(args, disp));
      found.map(|(reg, _)| reg)
   };
   let reads_flag = word(BURST).is_some_and(|flag| {
      let mut loads = steps.iter().filter_map(|step| step.op.load());
      loads.any(|(_, place)| place == Place::byte(flag, 0))
   });
   reads_flag
      && KEY.into_iter().all(|disp| word(disp).is_some())
      && func.calls().iter().any(|query| queries.contains(query))
}
