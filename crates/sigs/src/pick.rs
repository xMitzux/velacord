use crate::Found;

pub trait Pick: Iterator + Sized {
   fn lone(mut self) -> Option<Self::Item> {
      let first = self.next()?;
      self.next().is_none().then_some(first)
   }

   fn single(mut self, what: &str) -> Found<Self::Item> {
      let Some(first) = self.next() else {
         return Err(format!("{what} fits 0 times"));
      };
      match self.count() {
         0 => Ok(first),
         more => Err(format!("{what} fits {} times", more + 1)),
      }
   }

   fn decoded<T>(self, what: &str, mut decode: impl FnMut(Self::Item) -> Found<T>) -> Found<T> {
      let mut refusal = None;
      let mut found = Vec::new();
      for candidate in self {
         match decode(candidate) {
            Ok(value) => found.push(value),
            Err(err) => refusal = Some(err),
         }
      }
      match refusal {
         Some(err) if found.is_empty() => Err(err),
         _ => found.into_iter().single(what),
      }
   }

   fn alike(mut self, what: &str) -> Found<Self::Item>
   where
      Self::Item: PartialEq,
   {
      let first = self.next().ok_or_else(|| format!("no {what}"))?;
      if self.all(|other| other == first) {
         return Ok(first);
      }
      Err(format!("{what} fits more than once"))
   }

   fn settled(self) -> Vec<Self::Item>
   where
      Self::Item: Ord,
   {
      let mut list = self.collect::<Vec<_>>();
      crate::distinct(&mut list);
      list
   }

   fn tally(self) -> Vec<(usize, Self::Item)>
   where
      Self::Item: Ord + Copy,
   {
      let mut all = self.collect::<Vec<_>>();
      all.sort_unstable();
      let same = all.chunk_by(PartialEq::eq);
      let mut counts = same.map(|same| (same.len(), same[0])).collect::<Vec<_>>();
      counts.sort_by_key(|&(count, _)| std::cmp::Reverse(count));
      counts
   }

   fn modes(self) -> Vec<Self::Item>
   where
      Self::Item: Ord + Copy,
   {
      let mut counts = self.tally();
      let most = counts.first().map_or(0, |&(count, _)| count);
      counts.retain(|&(count, _)| count == most);
      counts.into_iter().map(|(_, item)| item).collect()
   }

   fn commonest(self, least: usize) -> Option<Self::Item>
   where
      Self::Item: Ord + Copy,
   {
      let (count, most) = self.tally().into_iter().next()?;
      (count >= least).then_some(most)
   }

   fn leading(self, what: &str, least: usize) -> Found<Self::Item>
   where
      Self::Item: Ord + Copy,
   {
      let counts = self.tally();
      match counts[..] {
         [(top, leader), ref rest @ ..]
            if top >= least && rest.first().is_none_or(|&(next, _)| next < top) =>
         {
            Ok(leader)
         },
         _ => {
            Err(format!(
               "{} candidates for {what}, and none stands out",
               counts.len()
            ))
         },
      }
   }

   fn ahead<T: Ord + Copy>(self, what: &str, margin: usize) -> Found<T>
   where
      Self: Iterator<Item = (usize, T)>,
   {
      let mut ranked = self.collect::<Vec<_>>();
      ranked.sort_unstable();
      match ranked[..] {
         [(_, only)] => Ok(only),
         [.., (next, _), (top, first)] if top >= next * margin => Ok(first),
         _ => Err(format!("{what} is not clear among {}", ranked.len())),
      }
   }

   fn agreed(self, what: &str) -> Found<Self::Item>
   where
      Self::Item: Ord,
   {
      self.settled().into_iter().single(what)
   }
}

impl<I: Iterator> Pick for I {}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn modes_are_all_the_most_frequent() {
      assert_eq!([9, 5, 3, 5, 3].into_iter().modes(), [3, 5]);
      assert_eq!([2, 8, 2].into_iter().modes(), [2]);
      assert_eq!([0; 0].into_iter().modes(), []);
   }

   #[test]
   fn a_single_pick_counts_what_it_saw() {
      assert_eq!([7].into_iter().single("seven"), Ok(7));
      assert_eq!(
         [7, 7].into_iter().single("seven"),
         Err("seven fits 2 times".to_owned())
      );
      assert_eq!(
         [0; 0].into_iter().single("seven"),
         Err("seven fits 0 times".to_owned())
      );
   }

   #[test]
   fn only_one_candidate_may_decode() {
      let even = |number: i32| {
         if number % 2 == 0 {
            Ok(number)
         } else {
            Err(format!("{number} is odd"))
         }
      };
      assert_eq!([1, 2, 3].into_iter().decoded("even", even), Ok(2));
      assert_eq!(
         [1, 3].into_iter().decoded("even", even),
         Err("3 is odd".to_owned())
      );
      assert_eq!(
         [2, 3, 4].into_iter().decoded("even", even),
         Err("even fits 2 times".to_owned())
      );
   }

   #[test]
   fn the_commonest_may_share_its_place() {
      assert_eq!([3, 1, 3, 1, 2].into_iter().commonest(2), Some(1));
      assert_eq!([3, 1, 3].into_iter().commonest(2), Some(3));
      assert_eq!([3, 1, 3].into_iter().commonest(3), None);
      assert_eq!([0; 0].into_iter().commonest(0), None);
   }

   #[test]
   fn the_leader_is_ahead_of_all_others() {
      assert_eq!([1, 2, 2].into_iter().leading("two", 2), Ok(2));
      assert!([1, 2, 2].into_iter().leading("two", 3).is_err());
      assert!([1, 1, 2, 2].into_iter().leading("two", 1).is_err());
      assert_eq!([1].into_iter().leading("one", 1), Ok(1));
      assert_eq!([3, 1, 2, 2, 3].into_iter().tally(), [
         (2, 2),
         (2, 3),
         (1, 1)
      ]);
      assert!([0; 0].into_iter().leading("nothing", 1).is_err());
   }

   #[test]
   fn counted_votes_need_their_margin() {
      assert_eq!([(1, 'a')].into_iter().ahead("vote", 9), Ok('a'));
      assert_eq!([(2, 'a'), (6, 'b')].into_iter().ahead("vote", 3), Ok('b'));
      assert!([(2, 'a'), (5, 'b')].into_iter().ahead("vote", 3).is_err());
      assert!([(0, 'a'); 0].into_iter().ahead("vote", 1).is_err());
   }

   #[test]
   fn repeats_agree_and_differences_do_not() {
      assert_eq!([7, 7].into_iter().agreed("seven"), Ok(7));
      assert_eq!([0.5, 0.5].into_iter().alike("half"), Ok(0.5));
      assert!([0.5, 1.5].into_iter().alike("half").is_err());
      assert!([7, 8, 7].into_iter().agreed("seven").is_err());
      assert_eq!([3, 1, 3].into_iter().settled(), [1, 3]);
      assert_eq!([7, 7].into_iter().lone(), None);
      assert_eq!([7].into_iter().lone(), Some(7));
   }
}
