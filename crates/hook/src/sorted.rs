use std::thread;

use crate::parallel;

const WORTH_SHARING: usize = 1 << 17;

#[must_use]
pub fn join(lists: Vec<Vec<u64>>) -> Vec<u64> {
   let longest = lists.iter().max_by_key(|list| list.len());
   let Some(longest) = longest.filter(|list| !list.is_empty()) else {
      return Vec::new();
   };
   let keys = lists.iter().map(Vec::len).sum();
   let shares = if keys < WORTH_SHARING { 1 } else { parallel::cores() };
   let mut joined = vec![0; keys];
   let mut left: Vec<&[u64]> = lists.iter().map(Vec::as_slice).collect();
   thread::scope(|scope| {
      let mut rest = joined.as_mut_slice();
      for share in 1..shares {
         let limit = longest[longest.len() * share / shares];
         let parts: Vec<&[u64]> = left.iter_mut().filter_map(|list| split_below(list, limit)).collect();
         let Some(room) = rest.split_off_mut(..parts.iter().map(|part| part.len()).sum()) else {
            break;
         };
         scope.spawn(|| fill(room, parts));
      }
      fill(rest, left);
   });
   joined
}

fn split_below<'k>(list: &mut &'k [u64], limit: u64) -> Option<&'k [u64]> {
   list.split_off(..list.partition_point(|key| *key < limit))
}

fn fill(room: &mut [u64], parts: Vec<&[u64]>) {
   let mut at = 0;
   for part in parts {
      room[at..at + part.len()].copy_from_slice(part);
      at += part.len();
   }
   room.sort();
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn joined_lists_hold_every_key_in_order() {
      let mut dice = 1_u64;
      let mut roll = |below: u64| {
         dice = dice.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
         (dice >> 24) % below
      };
      for (lists, longest, below) in [(0, 1, 1), (1, 9, 9), (7, 40, 5), (3, 400_000, 1 << 39), (18, 30_000, 11)] {
         let lists: Vec<Vec<u64>> = (0..lists)
            .map(|_| {
               let mut list: Vec<u64> = (0..roll(longest)).map(|_| roll(below)).collect();
               list.sort_unstable();
               list
            })
            .collect();
         let mut expected = lists.concat();
         expected.sort_unstable();
         assert!(join(lists) == expected, "{longest} below {below}");
      }
   }
}
