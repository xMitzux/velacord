use std::collections::HashSet;

use crate::{
   Found,
   index::{
      Func,
      Index,
      Isa,
      Op,
      Reg,
      Step,
      Value,
      flow::{
         self,
         Val,
      },
   },
   locate::{
      entry_hookable,
      regs_of,
      stack_arity,
   },
   one,
};

pub const FRIENDS_BADGE: &[u8] = b"dm-friends-badge";
pub const MESSAGE_REQUESTS_BADGE: &[u8] = b"dm-message-requests-badge";
const PENDING_TAB: &[u8] = b"FRIENDS_SECTION_PENDING";
const FRIENDS_LINK: &[u8] = b"dm-friends-link";
const MESSAGE_REQUESTS_LINK: &[u8] = b"dm-message-requests-link";
const FRIENDS_LABEL: &[u8] = b"Friends";
const MESSAGE_REQUESTS_LABEL: &[u8] = b"Message Requests";
const BADGE_REACH: usize = 0x40;

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct PendingCounts {
   pub badges:           Badges,
   pub friend_requests:  usize,
   pub message_requests: usize,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub enum Badges {
   ById(Vec<usize>),
   PerRow {
      friends:          usize,
      message_requests: usize,
   },
}

impl Badges {
   #[must_use]
   pub fn funcs(&self) -> Vec<usize> {
      match self {
         Self::ById(funcs) => funcs.clone(),
         Self::PerRow {
            friends,
            message_requests,
         } => vec![*friends, *message_requests],
      }
   }
}

pub fn pending_counts(ix: &Index<'_>) -> Found<PendingCounts> {
   let (badges, friend_requests, message_requests) = if ix.text(FRIENDS_BADGE).is_empty() {
      let (friends, friend_requests) = row_badge(ix, FRIENDS_LINK, FRIENDS_LABEL)?;
      let (requests, message_requests) =
         row_badge(ix, MESSAGE_REQUESTS_LINK, MESSAGE_REQUESTS_LABEL)?;
      let badges = Badges::PerRow {
         friends,
         message_requests: requests,
      };
      (badges, friend_requests, message_requests)
   } else {
      let (list, friends_call, badge) = badge_call(ix, FRIENDS_BADGE)?;
      let (requests_list, requests_call, requests_badge) =
         badge_call(ix, MESSAGE_REQUESTS_BADGE)?;
      let badges = if badge == requests_badge {
         vec![badge]
      } else if same_shape(ix, badge, requests_badge) || same_arity(ix, badge, requests_badge) {
         vec![badge, requests_badge]
      } else {
         return Err(format!(
            "the DM badges are drawn by {badge:#x} and {requests_badge:#x}"
         ));
      };
      (
         Badges::ById(badges),
         count_source(ix, &list, friends_call, 2)?,
         count_source(ix, &requests_list, requests_call, 2)?,
      )
   };
   let counter = ix.func(friend_requests)?;
   if !counts_incoming(&counter) && called_tallies(ix, &counter).is_empty() {
      return Err(format!(
         "friend requests count at {friend_requests:#x} compares no type with 3"
      ));
   }
   Ok(PendingCounts {
      badges,
      friend_requests,
      message_requests,
   })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum FriendRequests {
   Inlined,
   Called,
   Tallied,
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct Home {
   pub func:            usize,
   pub friend_requests: FriendRequests,
}

pub fn home_count(ix: &Index<'_>, found: &PendingCounts) -> Found<Home> {
   let plain = |func: &Func<'_>| {
      !returns_badge(ix, func) && !reads_arg(ix, func, 1) && !reads_arg(ix, func, 2)
   };
   home(
      ix,
      found.friend_requests,
      "Home count",
      |func| counts_incoming(func) && plain(func),
      plain,
      |func| plain(func) && func.calls().contains(&found.message_requests),
   )
}

fn home(
   ix: &Index<'_>,
   friend_requests: usize,
   what: &str,
   inlined: impl Fn(&Func<'_>) -> bool,
   called: impl Fn(&Func<'_>) -> bool,
   tallied: impl Fn(&Func<'_>) -> bool,
) -> Found<Home> {
   let home = |func: Func<'_>, how| {
      Home {
         func:            func.start,
         friend_requests: how,
      }
   };
   let counter = ix.func(friend_requests)?;
   if let Some(first) = called_tallies(ix, &counter).first() {
      let sources = counter.calls();
      return first
         .callers()
         .filter(|func| {
            let mut calls = func.calls();
            calls.extend(
               func
                  .loads()
                  .into_iter()
                  .filter_map(|at| ix.image.read_usize(at)),
            );
            func.start != friend_requests
               && sources.iter().all(|source| calls.contains(source))
               && tallied(func)
         })
         .one(what)
         .map(|func| home(func, FriendRequests::Tallied));
   }
   game_requests(ix, friend_requests)
      .and_then(|game| {
         game
            .callers()
            .filter(|func| func.start != friend_requests && inlined(func))
            .one(what)
      })
      .map(|func| home(func, FriendRequests::Inlined))
      .or_else(|err| {
         ix.func(friend_requests)?
            .callers()
            .filter(|func| {
               store_calls(ix, func).is_ok_and(|calls| calls.contains(&friend_requests))
                  && called(func)
            })
            .one(what)
            .map(|func| home(func, FriendRequests::Called))
            .map_err(|_| err)
      })
}

fn store_calls(ix: &Index<'_>, func: &Func<'_>) -> Found<Vec<usize>> {
   let store = ix.isa.arg(0).ok_or("no first argument register")?;
   let mut calls = Vec::new();
   flow::follow(ix.isa, &func.steps(), store, |step, holds| {
      if let Op::Call(target) = step.op
         && holds(store)
      {
         calls.push(target);
      }
   });
   Ok(calls)
}

fn reads_arg(ix: &Index<'_>, func: &Func<'_>, index: usize) -> bool {
   let Some(arg) = ix.isa.arg(index) else {
      return false;
   };
   for step in func.steps() {
      let reads = match step.op {
         Op::Move { src, .. } => src == arg,
         Op::Load { base, .. } | Op::Offset { base, .. } => base == arg,
         Op::Store { value, base, .. } => base == arg || value == Value::Reg(arg),
         _ => false,
      };
      if reads {
         return true;
      }
      if step.writes & 1 << arg != 0 || matches!(step.op, Op::Call(_)) {
         return false;
      }
   }
   false
}

pub fn home_badge(ix: &Index<'_>, found: &PendingCounts) -> Found<Home> {
   home(
      ix,
      found.friend_requests,
      "Home badge",
      |func| returns_badge(ix, func),
      |func| returns_badge(ix, func) && !reads_arg(ix, func, 2),
      |func| returns_badge(ix, func),
   )
}

const TAB_WORDS: u8 = 0b1_1111;

pub const TALLIES: usize = 2;

pub fn relationship_counts(ix: &Index<'_>) -> Found<Vec<usize>> {
   const DEPTH: usize = 4;
   let tallies_by = |level: &[Func<'_>], sorts: fn(&Func<'_>) -> bool| {
      let sorting = level
         .iter()
         .filter(|func| sorts(func))
         .map(|func| (func.start, filled_words(ix, func)))
         .collect::<Vec<_>>();
      let widest = if sorting.iter().any(|&(_, words)| words == u8::MAX) {
         u8::MAX
      } else {
         TAB_WORDS
      };
      sorting
         .into_iter()
         .filter(|&(_, words)| words & widest == widest)
         .map(|(callee, _)| callee)
         .collect::<Vec<_>>()
   };
   let mut level = ix
      .literal(PENDING_TAB)
      .iter()
      .chain(ix.literal(b"friends-button-mounted").iter())
      .chain(ix.module("title_bar_ui.rs").iter())
      .chain(ix.module("nav/friends.rs").iter())
      .copied()
      .collect::<Vec<_>>();
   let mut seen = level.iter().map(|func| func.start).collect::<HashSet<_>>();
   let mut tallies = Vec::new();
   for _ in 0..DEPTH {
      level = level
         .iter()
         .flat_map(Func::calls)
         .filter(|&callee| seen.insert(callee))
         .collect::<Vec<_>>()
         .into_iter()
         .filter_map(|callee| ix.func(callee).ok())
         .collect();
      tallies = tallies_by(&level, sorts_relationships);
      if tallies.is_empty() {
         tallies = tallies_by(&level, switches_relationships);
      }
      if !tallies.is_empty() {
         break;
      }
   }
   tallies.sort_unstable();
   if tallies.len() > TALLIES {
      return Err(format!(
         "relationship counts matched {} times",
         tallies.len()
      ));
   }
   let (hookable, refused) = tallies
      .into_iter()
      .partition::<Vec<_>, _>(|&tally| entry_hookable(ix, tally).is_ok());
   if hookable.is_empty() {
      return Err(format!(
         "no tally can be hooked, {refused:x?} set x16 and x17 as they open"
      ));
   }
   Ok(hookable)
}

fn called_tallies<'ix>(ix: &'ix Index<'ix>, counter: &Func<'_>) -> Vec<Func<'ix>> {
   let mut calls = counter.calls();
   calls.sort_unstable();
   calls.dedup();
   calls
      .into_iter()
      .filter_map(|callee| ix.func(callee).ok())
      .filter(|tally| {
         (sorts_relationships(tally) || switches_relationships(tally))
            && filled_words(ix, tally) & TAB_WORDS == TAB_WORDS
      })
      .collect()
}

fn sorts_relationships(func: &Func<'_>) -> bool {
   let steps = func.steps();
   let compared = |value| {
      steps.iter().fold(0_u32, |regs, step| {
         match step.op {
            Op::Cmp { reg, value: with } if with == value => regs | 1 << reg,
            _ => regs,
         }
      })
   };
   compared(3) & compared(4) != 0
}

fn switches_relationships(func: &Func<'_>) -> bool {
   let steps = func.steps();
   steps.iter().enumerate().any(|(at, step)| {
      let Op::Cmp { reg, value: 3 } = step.op else {
         return false;
      };
      matches!(steps.get(at + 1).map(|step| step.op), Some(Op::Branch(_)))
         && steps
            .iter()
            .skip(at + 2)
            .take(2)
            .any(|step| matches!(step.op, Op::LoadIndexed { index, scale: 4, .. } if index == reg))
   })
}

fn filled_words(ix: &Index<'_>, func: &Func<'_>) -> u8 {
   let Some(slot) = ix.isa.slot() else {
      return 0;
   };
   let mut words = 0_u8;
   let mut fill = |offset: isize| {
      if offset % 8 == 0
         && let Ok(word @ 0..8) = usize::try_from(offset / 8)
      {
         words |= 1 << word;
      }
   };
   flow::follow(ix.isa, &func.steps(), slot, |step, holds| {
      match step.op {
         Op::Store {
            base,
            offset,
            size: 8,
            ..
         } if holds(base) => fill(offset),
         Op::StorePair {
            base,
            offset,
            size: 8,
            ..
         } if holds(base) => {
            fill(offset);
            fill(offset + 8);
         },
         _ => {},
      }
   });
   words
}

fn badge_call<'ix>(ix: &'ix Index<'ix>, id: &[u8]) -> Found<(Func<'ix>, usize, usize)> {
   let name = String::from_utf8_lossy(id);
   let loads = ix
      .text(id)
      .into_iter()
      .flat_map(|at| ix.loads_of(at..at + 1))
      .map(|(site, _)| site)
      .collect::<Vec<_>>();
   let load = one(&format!("{name} load"), &loads)?;
   let list = ix
      .function(load)
      .ok_or_else(|| format!("the {name} load at {load:#x} is in no function"))?;
   let (site, badge) = list
      .calls_at()
      .into_iter()
      .find(|&(site, _)| site > load)
      .filter(|&(site, _)| site - load <= BADGE_REACH)
      .ok_or_else(|| format!("no call follows the {name} load at {load:#x}"))?;
   Ok((list, site, badge))
}

fn row_badge(ix: &Index<'_>, link: &[u8], label: &[u8]) -> Found<(usize, usize)> {
   let name = String::from_utf8_lossy(link);
   let loads_of = |text: &[u8]| {
      ix.text(text)
         .into_iter()
         .flat_map(|at| ix.loads_of(at..at + 1))
         .map(|(site, _)| site)
         .collect::<Vec<_>>()
   };
   let load = one(&format!("{name} load"), &loads_of(link))?;
   let list = ix
      .function(load)
      .ok_or_else(|| format!("the {name} load at {load:#x} is in no function"))?;
   let labelled = loads_of(label)
      .into_iter()
      .filter_map(|site| ix.function(site).map(|func| func.start))
      .collect::<Vec<_>>();
   let calls = list
      .calls_at()
      .into_iter()
      .filter(|&(_, target)| labelled.contains(&target))
      .collect::<Vec<_>>();
   let [(site, badge)] = calls[..] else {
      return Err(format!(
         "{name}'s row calls {} builders that load its label",
         calls.len()
      ));
   };
   Ok((badge, count_source(ix, &list, site, 0)?))
}

fn count_source(ix: &Index<'_>, list: &Func<'_>, site: usize, count: usize) -> Found<usize> {
   let mut reg = ix.isa.slot_arg(count).ok_or("no count argument register")?;
   let steps = list.steps();
   let regs = regs_of(ix, &steps);
   let frame = |index: usize, base: Reg, offset: isize| {
      match regs[index][usize::from(base)] {
         Val::Stack(at) => Some(at + offset),
         _ => None,
      }
   };
   let mut spilled = None;
   let before = steps.partition_point(|step| step.at < site);
   for (index, step) in steps[..before].iter().enumerate().rev() {
      if let Some(slot) = spilled {
         if let Op::Store {
            value,
            base,
            offset,
            ..
         } = step.op
            && frame(index, base, offset) == Some(slot)
         {
            let Value::Reg(value) = value else {
               return Err(format!("the count at {:#x} is a constant", step.at));
            };
            reg = value;
            spilled = None;
         }
         continue;
      }
      match step.op {
         Op::Move { dst, src } if dst == reg => reg = src,
         Op::Load {
            reg: dst,
            base,
            offset,
            ..
         } if dst == reg && frame(index, base, offset).is_some() => {
            spilled = frame(index, base, offset);
         },
         Op::Call(target) if reg == ix.isa.ret() => {
            if let Some(callee) = list.through_outlined(target) {
               return Ok(callee);
            }
         },
         Op::Call(_) if ix.isa.caller_saved() & 1 << reg != 0 => {
            return Err(format!("a call at {:#x} clobbers the count", step.at));
         },
         _ if step.writes & 1 << reg != 0 => {
            return Err(format!("the count at {:#x} is no call's result", step.at));
         },
         _ => {},
      }
   }
   Err(format!("the badge call at {site:#x} has no count source"))
}

fn game_requests<'ix>(ix: &'ix Index<'ix>, friend_requests: usize) -> Found<Func<'ix>> {
   let mut calls = store_calls(ix, &ix.func(friend_requests)?)?;
   calls.dedup();
   let [game_requests] = calls[..] else {
      return Err(format!(
         "friend requests count at {friend_requests:#x} passes its store to {} calls, not 1",
         calls.len()
      ));
   };
   ix.func(game_requests)
}

fn counts_incoming(func: &Func<'_>) -> bool {
   func.steps().iter().any(|step| {
      matches!(
         step.op,
         Op::Cmp { value: 3, .. }
            | Op::CmpMem {
               value: 3,
               size: 1,
               ..
            }
      )
   })
}

fn returns_badge(ix: &Index<'_>, func: &Func<'_>) -> bool {
   let second: Reg = match ix.isa {
      Isa::X86_64 { .. } => 2,
      Isa::Aarch64 => 1,
      Isa::Thumb2 => return false,
   };
   let ret = ix.isa.ret();
   let steps = func.steps();
   let tail = steps
      .iter()
      .rposition(|step| matches!(step.op, Op::Call(_)))
      .map_or(&steps[..], |last| &steps[last + 1..]);
   let returned = steps.iter().fold(1_u32 << ret, |regs, step| {
      match step.op {
         Op::Move { dst, src } if dst == ret => regs | 1 << src,
         _ => regs,
      }
   });
   let state = steps
      .iter()
      .any(|step| matches!(step.op, Op::Imm { reg, value: 2 } if returned & 1 << reg != 0));
   let sets_second = |run: &[Step]| run.iter().any(|step| step.writes & 1 << second != 0);
   let before_ret = steps.iter().enumerate().any(|(at, step)| {
      step.op == Op::Ret && {
         let start = steps[..at]
            .iter()
            .rposition(|step| matches!(step.op, Op::Call(_) | Op::Branch(_) | Op::Jump(_)))
            .map_or(0, |last| last + 1);
         sets_second(&steps[start..at])
      }
   });
   state && (sets_second(tail) || before_ret)
}

fn same_arity(ix: &Index<'_>, first: usize, second: usize) -> bool {
   let arity = |func: usize| ix.func(func).ok().and_then(|func| stack_arity(ix, &func));
   let first = arity(first);
   first.is_some() && first == arity(second)
}

fn same_shape(ix: &Index<'_>, first: usize, second: usize) -> bool {
   let shape = |func: usize| {
      ix.func(func).map(|func| {
         func
            .flat_steps()
            .iter()
            .map(|step| {
               let op = match step.op {
                  Op::Call(_) => Op::Call(0),
                  Op::Jump(_) => Op::Jump(0),
                  Op::Branch(_) => Op::Branch(0),
                  Op::Addr { reg, .. } => Op::Addr { reg, target: 0 },
                  Op::Global { store, .. } => Op::Global { target: 0, store },
                  op => op,
               };
               (step.len, op)
            })
            .collect::<Vec<_>>()
      })
   };
   let (Ok(first), Ok(second)) = (shape(first), shape(second)) else {
      return false;
   };
   let mut row = vec![0_usize; second.len() + 1];
   for step in &first {
      let mut diagonal = 0;
      for (at, other) in second.iter().enumerate() {
         let above = row[at + 1];
         row[at + 1] = if step == other {
            diagonal + 1
         } else {
            above.max(row[at])
         };
         diagonal = above;
      }
   }
   let common = row[second.len()];
   first.len().max(second.len()) <= common + common / 32
}
