use std::{
   cell::{
      Cell,
      RefCell,
   },
   collections::VecDeque,
};

const DISCORD_EPOCH: u64 = 1_420_070_400_000;
const KEPT: usize = 200;
const ENOUGH: usize = 5;
const ASLEEP_MS: u64 = 60_000;
const SETTLE_MS: u64 = 60_000;

#[derive(Clone, Copy)]
struct Arrival {
   at:   u64,
   took: i64,
}

thread_local! {
   static ARRIVALS: RefCell<VecDeque<Arrival>> = RefCell::default();
   static AWAKE: Cell<u64> = const { Cell::new(0) };
   static IGNORE_UNTIL: Cell<u64> = const { Cell::new(0) };
}

pub fn awake(at: u64) {
   let last = AWAKE.replace(at);
   if last != 0 && at.saturating_sub(last) > ASLEEP_MS {
      IGNORE_UNTIL.set(at + SETTLE_MS);
   }
}

fn signed(ms: u64) -> i64 {
   i64::try_from(ms).unwrap_or(i64::MAX)
}

pub fn arrived(message: u64, at: u64) {
   awake(at);
   if at < IGNORE_UNTIL.get() {
      return;
   }
   let sent = (message >> 22) + DISCORD_EPOCH;
   ARRIVALS.with_borrow_mut(|arrivals| {
      if arrivals.len() >= KEPT {
         arrivals.pop_front();
      }
      arrivals.push_back(Arrival {
         at,
         took: signed(at) - signed(sent),
      });
   });
}

pub fn since(from: u64) -> Option<Vec<u64>> {
   ARRIVALS.with_borrow(|arrivals| {
      if arrivals.len() < ENOUGH {
         return None;
      }
      let fastest = arrivals.iter().map(|arrival| arrival.took).min()?;
      Some(
         arrivals
            .iter()
            .filter(|arrival| arrival.at >= from)
            .map(|arrival| (arrival.took - fastest).unsigned_abs())
            .collect(),
      )
   })
}
