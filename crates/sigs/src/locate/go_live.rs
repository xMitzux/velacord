use std::collections::BTreeSet;

use crate::{
   Found,
   index::{
      CodeMap,
      Func,
      Isa,
      Op,
   },
};

const PICKED: &[u8] = b"go live: the system picker's pick didn't start";
const LEFT: &[u8] = b"go live: we left a stream's channel; stopping it";
const RECONNECT: &[u8] = b"go live: reconnect window ended";
const ACTIVITY: &[u8] = b"activity-frame:activity:";
const MOST_WRAPPER: usize = 0x40;
const LEAST_STOP: usize = 0x80;
const MOST_STOP: usize = 0x400;
const MOST_STOP_CALLERS: usize = 16;
const MOST_END: usize = 0x100;
const MOST_END_CALLS: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct GoLive {
   pub start: usize,
   pub stop:  usize,
}

pub fn go_live(ix: &CodeMap<'_>) -> Found<GoLive> {
   let Isa::X86_64 { win64: true } = ix.isa else {
      return Err("streams are only looked up on Windows".to_owned());
   };
   Ok(GoLive {
      start: start(ix)?,
      stop:  end(ix, forget(ix)?)?,
   })
}

fn start(ix: &CodeMap<'_>) -> Found<usize> {
   let activity = ix
      .literal(ACTIVITY)
      .iter()
      .map(|func| func.start)
      .collect::<BTreeSet<_>>();
   if activity.len() < 2 {
      return Err(format!(
         "{} functions read activity sources",
         activity.len()
      ));
   }
   let picked = ix.literal(PICKED).one("picking what to stream")?;
   let starts = picked
      .calls()
      .into_iter()
      .collect::<BTreeSet<_>>()
      .into_iter()
      .filter(|&at| {
         ix.func(at)
            .is_ok_and(|wrapper| starts_with_source(ix, &wrapper, &activity))
      })
      .collect::<Vec<_>>();
   crate::one("Go Live start", &starts)
}

fn starts_with_source(ix: &CodeMap<'_>, wrapper: &Func<'_>, activity: &BTreeSet<usize>) -> bool {
   if wrapper.size() > MOST_WRAPPER {
      return false;
   }
   let Some(channel) = ix.isa.arg(2) else {
      return false;
   };
   let mut cleared = false;
   let mut inner = None;
   for step in wrapper.steps() {
      match step.op {
         Op::Imm { reg, value: 0 } if reg == channel => cleared = true,
         Op::Call(target) if inner.is_none() => inner = Some(target),
         Op::Call(_) => return false,
         _ => {},
      }
   }
   let Some(inner) = inner.filter(|_| cleared) else {
      return false;
   };
   ix.func(inner).is_ok_and(|inner| {
      inner
         .calls()
         .into_iter()
         .filter(|call| activity.contains(call))
         .collect::<BTreeSet<_>>()
         .len()
         >= 2
   })
}

fn end(ix: &CodeMap<'_>, forget: usize) -> Found<usize> {
   let ends = ix
      .func(forget)?
      .callers()
      .into_iter()
      .filter(|func| {
         let calls = func.calls();
         func.size() <= MOST_END
            && calls.len() <= MOST_END_CALLS
            && calls
               .iter()
               .position(|&call| call == forget)
               .is_some_and(|before| before > 0)
      })
      .map(|func| func.start)
      .collect::<BTreeSet<_>>()
      .into_iter()
      .collect::<Vec<_>>();
   crate::one("the end of a stream", &ends)
}

fn forget(ix: &CodeMap<'_>) -> Found<usize> {
   let left = ix.literal(LEFT).one("Go Live channel leave")?;
   let reconnect = ix.literal(RECONNECT).one("Go Live reconnect end")?;
   let ended = reconnect.calls().into_iter().collect::<BTreeSet<_>>();
   let stops = left
      .calls()
      .into_iter()
      .collect::<BTreeSet<_>>()
      .into_iter()
      .filter(|at| ended.contains(at))
      .filter(|&at| {
         ix.func(at).is_ok_and(|func| {
            (LEAST_STOP..=MOST_STOP).contains(&func.size())
               && func.callers().len() <= MOST_STOP_CALLERS
         })
      })
      .collect::<Vec<_>>();
   crate::one("tidying up after a stream", &stops)
}
