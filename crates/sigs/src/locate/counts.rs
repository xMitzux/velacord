use std::collections::HashSet;

use crate::{
   Found,
   index::{
      CodeMap,
      Func,
      Isa,
      Op,
      Reg,
      RegSet,
      Step,
      Value,
   },
   locate::{
      arguments_on_stack,
      check_entry_for_hook,
   },
   pick::Pick,
};

pub const REQUESTS_MARK: &[u8] = b"dm-message-requests-badge";
pub const FRIENDS_MARK: &[u8] = b"dm-friends-badge";

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct OpenTallies {
   pub badges:   Badges,
   pub counters: ByRow,
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct ByRow {
   pub friends:  usize,
   pub requests: usize,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub enum Badges {
   ById(Vec<usize>),
   PerRow(ByRow),
}

impl Badges {
   #[must_use]
   pub fn funcs(&self) -> Vec<usize> {
      match self {
         Self::ById(all) => all.clone(),
         Self::PerRow(rows) => vec![rows.friends, rows.requests],
      }
   }

   fn named(ix: &CodeMap<'_>, rows: ByRow) -> Found<Self> {
      let ByRow { friends, requests } = rows;
      if friends == requests {
         return Ok(Self::ById(vec![friends]));
      }
      if !is_copy(ix, friends, requests) {
         return Err(format!(
            "two places draw DM badges, {friends:#x} and {requests:#x}"
         ));
      }
      Ok(Self::ById(vec![friends, requests]))
   }
}

struct Row<'ix> {
   list:  Func<'ix>,
   call:  usize,
   badge: usize,
}

impl<'ix> Row<'ix> {
   fn list(ix: &'ix CodeMap<'ix>, id: &[u8]) -> Found<(Func<'ix>, usize)> {
      let name = String::from_utf8_lossy(id);
      let load = ix.text_uses(id).single(&format!("{name} load"))?;
      let list = ix.function(load);
      let list = list.ok_or_else(|| format!("{load:#x} reads {name}, but no function is there"))?;
      Ok((list, load))
   }

   fn with_badge_id(ix: &'ix CodeMap<'ix>, id: &[u8]) -> Found<Self> {
      const REACH: usize = 0x40;
      let (list, load) = Self::list(ix, id)?;
      let mut calls = list.calls_near().into_iter();
      let next = calls.find(|&(site, _)| site > load);
      let (call, badge) = next
         .filter(|&(site, _)| site - load <= REACH)
         .ok_or_else(|| format!("after {load:#x} reads the badge's id, nothing is called"))?;
      Ok(Self { list, call, badge })
   }

   fn with_label(ix: &'ix CodeMap<'ix>, link: &[u8], label: &[u8]) -> Found<Self> {
      let (list, _) = Self::list(ix, link)?;
      let labelled = ix.text_users(label);
      let calls = list.calls_near().into_iter();
      let what = format!("{} row's labelled builder", String::from_utf8_lossy(link));
      let (call, badge) = calls
         .filter(|&(_, callee)| labelled.starts_with(callee))
         .single(&what)?;
      Ok(Self { list, call, badge })
   }

   fn counter(&self, ix: &CodeMap<'_>, position: usize) -> Found<usize> {
      let count = ix.isa.takes_after_slot(position)?;
      let body = self.list.body();
      let drawn = body.find(self.call);
      let source = drawn.and_then(|at| body.call_behind(at, count)?.op().callee());
      let source = source.and_then(|callee| self.list.past_split_parts(callee));
      source.ok_or_else(|| format!("no call returns the count given at {:#x}", self.call))
   }
}

pub fn open_tallies(ix: &CodeMap<'_>) -> Found<OpenTallies> {
   let has_ids = !ix.text(FRIENDS_MARK).is_empty();
   let (friends, requests) = if has_ids {
      let friends = Row::with_badge_id(ix, FRIENDS_MARK)?;
      (friends, Row::with_badge_id(ix, REQUESTS_MARK)?)
   } else {
      let friends = Row::with_label(ix, b"dm-friends-link", b"Friends")?;
      let requests = Row::with_label(ix, b"dm-message-requests-link", b"Message Requests")?;
      (friends, requests)
   };
   let drawn = ByRow {
      friends:  friends.badge,
      requests: requests.badge,
   };
   let (badges, count) = if has_ids {
      (Badges::named(ix, drawn)?, 2)
   } else {
      (Badges::PerRow(drawn), 0)
   };
   let counters = ByRow {
      friends:  friends.counter(ix, count)?,
      requests: requests.counter(ix, count)?,
   };
   let counter = ix.func(counters.friends)?;
   if !tallies_incoming(&counter) && tallies_it_calls(ix, &counter).is_empty() {
      return Err(format!(
         "{:#x} counts friend requests without looking for type {INCOMING}",
         counters.friends
      ));
   }
   Ok(OpenTallies { badges, counters })
}

fn is_copy(ix: &CodeMap<'_>, first: usize, second: usize) -> bool {
   let (Ok(first), Ok(second)) = (ix.func(first), ix.func(second)) else {
      return false;
   };
   let takes = arguments_on_stack(ix, &first);
   if takes.is_some() && takes == arguments_on_stack(ix, &second) {
      return true;
   }
   let shape = |func: Func<'_>| {
      let steps = func.plain_steps().into_iter();
      steps
         .map(|step| (step.len, unplaced(step.op)))
         .collect::<Vec<_>>()
   };
   let (first, second) = (shape(first), shape(second));
   let common = common_len(&first, &second);
   first.len().max(second.len()) <= common + common / 32
}

const fn unplaced(op: Op) -> Op {
   const NOWHERE: usize = 0;
   match op {
      Op::Addr { reg, .. } => {
         Op::Addr {
            reg,
            target: NOWHERE,
         }
      },
      Op::Global { store, .. } => {
         Op::Global {
            store,
            target: NOWHERE,
         }
      },
      Op::Fork(_) => Op::Fork(NOWHERE),
      Op::Jump(_) => Op::Jump(NOWHERE),
      Op::Call(_) => Op::Call(NOWHERE),
      other => other,
   }
}

fn common_len<T: PartialEq>(first: &[T], second: &[T]) -> usize {
   let mut above = vec![0; second.len() + 1];
   let mut row = above.clone();
   for left in first {
      for (at, right) in second.iter().enumerate() {
         row[at + 1] = if left == right {
            above[at] + 1
         } else {
            above[at + 1].max(row[at])
         };
      }
      std::mem::swap(&mut above, &mut row);
   }
   above[second.len()]
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct Home {
   pub func:          usize,
   pub calls_counter: bool,
}

pub fn count_at_home(ix: &CodeMap<'_>, found: &OpenTallies) -> Found<Home> {
   let takes_more = |func: &Func<'_>| (1..=2).any(|position| uses_argument(ix, func, position));
   let plain = |func: &Func<'_>| !gives_badge(ix, func) && !takes_more(func);
   let home = HomeShape {
      what:    "Home count",
      inlined: &|func| tallies_incoming(func) && plain(func),
      called:  &plain,
      tallied: &|func| plain(func) && func.calls().contains(&found.counters.requests),
   };
   home.find(ix, found.counters.friends)
}

pub fn badge_at_home(ix: &CodeMap<'_>, found: &OpenTallies) -> Found<Home> {
   let badge = |func: &Func<'_>| gives_badge(ix, func);
   let home = HomeShape {
      what:    "Home badge",
      inlined: &badge,
      called:  &|func| badge(func) && !uses_argument(ix, func, 2),
      tallied: &badge,
   };
   home.find(ix, found.counters.friends)
}

struct HomeShape<'f> {
   what:    &'f str,
   inlined: &'f dyn Fn(&Func<'_>) -> bool,
   called:  &'f dyn Fn(&Func<'_>) -> bool,
   tallied: &'f dyn Fn(&Func<'_>) -> bool,
}

impl HomeShape<'_> {
   fn find(&self, ix: &CodeMap<'_>, friend_requests: usize) -> Found<Home> {
      let counter = ix.func(friend_requests)?;
      let home = |func: Func<'_>, calls_counter: bool| {
         Home {
            func: func.start,
            calls_counter,
         }
      };
      if let Some(tally) = tallies_it_calls(ix, &counter).first() {
         let sources = counter.calls();
         let homes = tally.callers().filter(|func| {
            let pointed = func.loads().filter_map(|at| ix.image.one_word_from(at));
            let reached = func.calls().into_iter().chain(pointed).collect::<Vec<_>>();
            func.start != friend_requests
               && sources.iter().all(|source| reached.contains(source))
               && (self.tallied)(func)
         });
         return Ok(home(homes.one(self.what)?, false));
      }
      let stores = calls_to_store(ix, &counter).into_iter();
      let game = stores.agreed("call that gets the friend requests' store");
      let inlined = game.and_then(|game| {
         let callers = ix.func(game)?.callers();
         let homes = callers.filter(|func| func.start != friend_requests && (self.inlined)(func));
         homes.one(self.what)
      });
      let err = match inlined {
         Ok(func) => return Ok(home(func, false)),
         Err(err) => err,
      };
      let asks = |func: &Func<'_>| calls_to_store(ix, func).contains(&friend_requests);
      let homes = counter
         .callers()
         .filter(|func| asks(func) && (self.called)(func));
      Ok(home(homes.into_iter().lone().ok_or(err)?, true))
   }
}

fn calls_to_store(ix: &CodeMap<'_>, func: &Func<'_>) -> Vec<usize> {
   let [store] = ix.isa.first_args();
   let steps = func.steps();
   let held = RegSet::along(ix.isa, &steps, store);
   let calls = steps.iter().zip(held).filter_map(|(step, held)| {
      let callee = step.op.callee()?;
      held.has(store).then_some(callee)
   });
   calls.collect()
}

fn uses_argument(ix: &CodeMap<'_>, func: &Func<'_>, position: usize) -> bool {
   let Some(arg) = ix.isa.arg(position) else {
      return false;
   };
   for step in func.steps().iter() {
      let taken = step.op.pointer().or_else(|| step.op.load());
      let given = step.op.store();
      if taken.is_some_and(|(_, from)| from.base == arg)
         || given.is_some_and(|(value, into)| into.base == arg || value == Value::Reg(arg))
      {
         return true;
      }
      if step.sets(arg) || step.op.callee().is_some() {
         return false;
      }
   }
   false
}

const INCOMING: u64 = 3;
const OUTGOING: u64 = 4;
const WORDS_PER_TAB: u8 = 0b1_1111;

pub const TALLIES: usize = 2;

pub fn friend_tallies(ix: &CodeMap<'_>) -> Found<Vec<usize>> {
   const DEPTH: usize = 4;
   let pages = [
      ix.literal(b"FRIENDS_SECTION_PENDING"),
      ix.literal(b"friends-button-mounted"),
      ix.module("title_bar_ui.rs"),
      ix.module("nav/friends.rs"),
   ];
   let mut level = pages.into_iter().flatten().collect::<Vec<_>>();
   let mut seen = level.iter().map(|func| func.start).collect::<HashSet<_>>();
   let mut tallies = Vec::new();
   for _ in 0..DEPTH {
      let callees = level.iter().flat_map(Func::calls);
      let fresh = callees
         .filter(|&callee| seen.insert(callee))
         .collect::<Vec<_>>();
      level = fresh
         .into_iter()
         .filter_map(|callee| ix.func(callee).ok())
         .collect();
      tallies = tallies_among(ix, &level, sorts_types);
      if tallies.is_empty() {
         tallies = tallies_among(ix, &level, switches_types);
      }
      if !tallies.is_empty() {
         break;
      }
   }
   let found = tallies.len();
   if found > TALLIES {
      return Err(format!("{found} functions count relationships"));
   }
   let can_hook = |tally: &usize| check_entry_for_hook(ix, *tally).is_ok();
   let (hookable, refused) = tallies.into_iter().partition::<Vec<_>, _>(can_hook);
   let why = || format!("all tallies use x16 and x17 at their start: {refused:x?}");
   if hookable.is_empty() {
      Err(why())
   } else {
      Ok(hookable)
   }
}

fn tallies_among(ix: &CodeMap<'_>, level: &[Func<'_>], tells: fn(&Func<'_>) -> bool) -> Vec<usize> {
   let tellers = level.iter().filter(|func| tells(func));
   let filled = tellers.map(|func| (func.start, words_it_fills(ix, func)));
   let filled = filled.collect::<Vec<_>>();
   let has_full = filled.iter().any(|&(_, words)| words == u8::MAX);
   let wanted = if has_full { u8::MAX } else { WORDS_PER_TAB };
   let tallies = filled
      .into_iter()
      .filter(|&(_, words)| words & wanted == wanted);
   tallies.map(|(func, _)| func).settled()
}

fn tallies_it_calls<'ix>(ix: &'ix CodeMap<'ix>, counter: &Func<'_>) -> Vec<Func<'ix>> {
   let callees = counter.calls().into_iter().settled().into_iter();
   let tallies = callees
      .filter_map(|callee| ix.func(callee).ok())
      .filter(|func| {
         let tells = sorts_types(func) || switches_types(func);
         tells && words_it_fills(ix, func) & WORDS_PER_TAB == WORDS_PER_TAB
      });
   tallies.collect()
}

fn sorts_types(func: &Func<'_>) -> bool {
   let steps = func.steps();
   let compared = |wanted: u64| {
      let compares = steps.iter().filter_map(move |step| {
         match step.op {
            Op::Cmp { reg, value } if value == wanted => Some(reg),
            _ => None,
         }
      });
      compares.collect::<HashSet<Reg>>()
   };
   !compared(INCOMING).is_disjoint(&compared(OUTGOING))
}

fn switches_types(func: &Func<'_>) -> bool {
   let steps = func.steps();
   steps.windows(4).any(|window| {
      let Op::Cmp {
         reg,
         value: INCOMING,
      } = window[0].op
      else {
         return false;
      };
      let picks_entry =
         |step: &Step| matches!(step.op, Op::LoadAt { index, scale: 4, .. } if index == reg);
      window[1].op.is_branch() && window[2..].iter().any(picks_entry)
   })
}

fn words_it_fills(ix: &CodeMap<'_>, func: &Func<'_>) -> u8 {
   let Some(slot) = ix.isa.slot() else {
      return 0;
   };
   let steps = func.steps();
   let held = RegSet::along(ix.isa, &steps, slot);
   let stores = steps.iter().zip(held).flat_map(|(step, held)| {
      let stores = step.op.stores().map(|(_, place)| place);
      stores.filter(move |place| held.has(place.base) && place.size == 8)
   });
   (0..8).zip(0_u8..).fold(0, |words, (word, bit)| {
      let filled = stores.clone().any(|place| place.disp == word * 8);
      words | u8::from(filled) << bit
   })
}

fn tallies_incoming(func: &Func<'_>) -> bool {
   func.has(|op| {
      matches!(
         op,
         Op::Cmp {
            value: INCOMING,
            ..
         } | Op::CmpMem {
            value: INCOMING,
            size: 1,
            ..
         }
      )
   })
}

fn gives_badge(ix: &CodeMap<'_>, func: &Func<'_>) -> bool {
   const SHOWN: u64 = 2;
   let ret = ix.isa.ret();
   let count = if ix.isa == Isa::Aarch64 { 1 } else { 2 };
   let steps = func.steps();
   let mut returned = RegSet::of(ret);
   for step in &steps {
      if let Op::Move { dst, src } = step.op
         && dst == ret
      {
         returned.add(src);
      }
   }
   let sets_kind = steps
      .iter()
      .filter_map(|step| step.op.constant())
      .any(|(reg, value)| value == SHOWN && returned.has(reg));
   let ends_run = |step: &Step| step.op.goes_to().is_some() || step.op.is_branch();
   let since = |end: usize, starts: &dyn Fn(&Step) -> bool| {
      let start = steps[..end].iter().rposition(starts);
      steps[start.map_or(0, |last| last + 1)..end]
         .iter()
         .any(|step| step.sets(count))
   };
   let after_last_call = since(steps.len(), &|step| step.op.callee().is_some());
   let mut returns = (0..steps.len()).filter(|&at| steps[at].op == Op::Ret);
   sets_kind && (after_last_call || returns.any(|at| since(at, &ends_run)))
}
