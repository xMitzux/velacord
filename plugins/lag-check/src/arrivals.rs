use std::collections::VecDeque;

use velacord_sdk::clock;

const KEPT: usize = 200;
const ENOUGH: usize = 5;
const ASLEEP_MS: u64 = 60_000;
const CALM_DOWN: u64 = 60_000;

#[derive(Clone, Copy)]
struct Arrival {
   at:   u64,
   took: i64,
}

velacord_sdk::memory! {
   ARRIVALS: VecDeque<Arrival>;
   AWAKE: Cell<u64>;
   IGNORE_UNTIL: Cell<u64>;
}

pub fn awake(at: u64) {
   let last = AWAKE.replace(at);
   if last != 0 && at.saturating_sub(last) > ASLEEP_MS {
      IGNORE_UNTIL.set(at + CALM_DOWN);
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
   let sent = clock::made(message);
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
