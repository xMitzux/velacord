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
      entry_hookable,
      stack_arity,
   },
   pick::Pick,
};

pub const MESSAGE_REQUESTS_BADGE: &[u8] = b"dm-message-requests-badge";
pub const FRIENDS_BADGE: &[u8] = b"dm-friends-badge";

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct PendingCounts {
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
            "the DM badges are drawn by {friends:#x} and {requests:#x}"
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
      let list = list.ok_or_else(|| format!("the {name} load at {load:#x} is in no function"))?;
      Ok((list, load))
   }

   fn with_badge_id(ix: &'ix CodeMap<'ix>, id: &[u8]) -> Found<Self> {
      const REACH: usize = 0x40;
      let (list, load) = Self::list(ix, id)?;
      let mut calls = list.calls_at().into_iter();
      let next = calls.find(|&(site, _)| site > load);
      let (call, badge) = next
         .filter(|&(site, _)| site - load <= REACH)
         .ok_or_else(|| format!("no call follows the badge id's load at {load:#x}"))?;
      Ok(Self { list, call, badge })
   }

   fn with_label(ix: &'ix CodeMap<'ix>, link: &[u8], label: &[u8]) -> Found<Self> {
      let (list, _) = Self::list(ix, link)?;
      let labelled = ix.text_users(label);
      let calls = list.calls_at().into_iter();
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
      let source = source.and_then(|callee| self.list.through_outlined(callee));
      source.ok_or_else(|| format!("no call returns the count given at {:#x}", self.call))
   }
}

pub fn pending_counts(ix: &CodeMap<'_>) -> Found<PendingCounts> {
   let has_ids = !ix.text(FRIENDS_BADGE).is_empty();
   let (friends, requests) = if has_ids {
      let friends = Row::with_badge_id(ix, FRIENDS_BADGE)?;
      (friends, Row::with_badge_id(ix, MESSAGE_REQUESTS_BADGE)?)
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
   if !counts_incoming(&counter) && called_tallies(ix, &counter).is_empty() {
      return Err(format!(
         "friend requests count at {:#x} compares no type with {INCOMING}",
         counters.friends
      ));
   }
   Ok(PendingCounts { badges, counters })
}

fn is_copy(ix: &CodeMap<'_>, first: usize, second: usize) -> bool {
   let (Ok(first), Ok(second)) = (ix.func(first), ix.func(second)) else {
      return false;
   };
   let takes = stack_arity(ix, &first);
   if takes.is_some() && takes == stack_arity(ix, &second) {
      return true;
   }
   let shape = |func: Func<'_>| {
      let steps = func.flat_steps().into_iter();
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
   let mut longest = vec![0; second.len() + 1];
   for left in first {
      let mut without_both = 0;
      for (at, right) in second.iter().enumerate() {
         let without_left = longest[at + 1];
         longest[at + 1] = if left == right {
            without_both + 1
         } else {
            without_left.max(longest[at])
         };
         without_both = without_left;
      }
   }
   longest[second.len()]
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct Home {
   pub func:          usize,
   pub calls_counter: bool,
}

pub fn home_count(ix: &CodeMap<'_>, found: &PendingCounts) -> Found<Home> {
   let plain = |func: &Func<'_>| {
      let takes_more = [1, 2]
         .into_iter()
         .any(|position| reads_arg(ix, func, position));
      !returns_badge(ix, func) && !takes_more
   };
   let home = HomeShape {
      what:    "Home count",
      inlined: &|func| counts_incoming(func) && plain(func),
      called:  &plain,
      tallied: &|func| plain(func) && func.calls().contains(&found.counters.requests),
   };
   home.find(ix, found.counters.friends)
}

pub fn home_badge(ix: &CodeMap<'_>, found: &PendingCounts) -> Found<Home> {
   let badge = |func: &Func<'_>| returns_badge(ix, func);
   let home = HomeShape {
      what:    "Home badge",
      inlined: &badge,
      called:  &|func| badge(func) && !reads_arg(ix, func, 2),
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
      if let Some(tally) = called_tallies(ix, &counter).first() {
         let sources = counter.calls();
         let homes = tally.callers().filter(|func| {
            let pointed = func
               .loads()
               .into_iter()
               .filter_map(|at| ix.image.read_usize(at));
            let reached = func.calls().into_iter().chain(pointed).collect::<Vec<_>>();
            func.start != friend_requests
               && sources.iter().all(|source| reached.contains(source))
               && (self.tallied)(func)
         });
         return Ok(Home {
            func:          homes.one(self.what)?.start,
            calls_counter: false,
         });
      }
      let inlined = store_calls(ix, &counter)
         .into_iter()
         .agreed("call that gets the friend requests' store")
         .and_then(|game| {
            let homes = ix.func(game)?.callers();
            let homes = homes.filter(|func| func.start != friend_requests && (self.inlined)(func));
            Ok(Home {
               func:          homes.one(self.what)?.start,
               calls_counter: false,
            })
         });
      inlined.or_else(|err| {
         let homes = counter
            .callers()
            .filter(|func| store_calls(ix, func).contains(&friend_requests) && (self.called)(func));
         let home = homes.into_iter().lone().ok_or(err)?;
         Ok(Home {
            func:          home.start,
            calls_counter: true,
         })
      })
   }
}

fn store_calls(ix: &CodeMap<'_>, func: &Func<'_>) -> Vec<usize> {
   let Some(store) = ix.isa.arg(0) else {
      return Vec::new();
   };
   let steps = func.steps();
   let held = RegSet::along(ix.isa, &steps, store);
   let passed = steps.iter().zip(held).filter(|(_, held)| held.has(store));
   passed.filter_map(|(step, _)| step.op.callee()).collect()
}

fn reads_arg(ix: &CodeMap<'_>, func: &Func<'_>, position: usize) -> bool {
   let Some(arg) = ix.isa.arg(position) else {
      return false;
   };
   let reads = |op: Op| {
      match op {
         Op::Move { src, .. } => src == arg,
         Op::Load { base, .. } | Op::Offset { base, .. } => base == arg,
         Op::Store { value, base, .. } => base == arg || value == Value::Reg(arg),
         _ => false,
      }
   };
   let steps = func.steps();
   let mut uses = steps
      .iter()
      .filter(|step| reads(step.op) || step.sets(arg) || step.op.callee().is_some());
   uses.next().is_some_and(|step| reads(step.op))
}

const INCOMING: u64 = 3;
const OUTGOING: u64 = 4;
const TAB_WORDS: u8 = 0b1_1111;

pub const TALLIES: usize = 2;

pub fn relationship_counts(ix: &CodeMap<'_>) -> Found<Vec<usize>> {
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
      return Err(format!("relationship counts matched {found} times"));
   }
   let can_hook = |tally: &usize| entry_hookable(ix, *tally).is_ok();
   let (hookable, refused) = tallies.into_iter().partition::<Vec<_>, _>(can_hook);
   let why = || format!("no tally can be hooked, {refused:x?} set x16 and x17 as they open");
   if hookable.is_empty() {
      Err(why())
   } else {
      Ok(hookable)
   }
}

fn tallies_among(ix: &CodeMap<'_>, level: &[Func<'_>], tells: fn(&Func<'_>) -> bool) -> Vec<usize> {
   let tellers = level.iter().filter(|func| tells(func));
   let filled = tellers.map(|func| (func.start, filled_words(ix, func)));
   let filled = filled.collect::<Vec<_>>();
   let has_full = filled.iter().any(|&(_, words)| words == u8::MAX);
   let wanted = if has_full { u8::MAX } else { TAB_WORDS };
   let tallies = filled
      .into_iter()
      .filter(|&(_, words)| words & wanted == wanted);
   tallies.map(|(func, _)| func).settled()
}

fn called_tallies<'ix>(ix: &'ix CodeMap<'ix>, counter: &Func<'_>) -> Vec<Func<'ix>> {
   let callees = counter.calls().into_iter().settled().into_iter();
   let tallies = callees
      .filter_map(|callee| ix.func(callee).ok())
      .filter(|func| {
         let tells = sorts_types(func) || switches_types(func);
         tells && filled_words(ix, func) & TAB_WORDS == TAB_WORDS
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

fn filled_words(ix: &CodeMap<'_>, func: &Func<'_>) -> u8 {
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

fn counts_incoming(func: &Func<'_>) -> bool {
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

fn returns_badge(ix: &CodeMap<'_>, func: &Func<'_>) -> bool {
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
