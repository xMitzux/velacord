use std::{
   panic,
   sync::atomic::{
      AtomicUsize,
      Ordering,
   },
   thread,
};

pub fn map<T: Sync, R: Send>(items: &[T], threads: usize, work: impl Fn(&T) -> R + Sync) -> Vec<R> {
   let next = AtomicUsize::new(0);
   let run = || {
      let mut done = Vec::new();
      loop {
         let at = next.fetch_add(1, Ordering::Relaxed);
         let Some(item) = items.get(at) else {
            return done;
         };
         done.push((at, work(item)));
      }
   };
   let mut done = thread::scope(|scope| {
      let helpers = (1..threads.min(items.len()))
         .map_while(|_| {
            thread::Builder::new()
               .name("velacord-worker".to_owned())
               .spawn_scoped(scope, &run)
               .ok()
         })
         .collect::<Vec<_>>();
      let mut done = run();
      for helper in helpers {
         done.extend(
            helper
               .join()
               .unwrap_or_else(|cause| panic::resume_unwind(cause)),
         );
      }
      done
   });
   done.sort_by_key(|(at, _)| *at);
   done.into_iter().map(|(_, result)| result).collect()
}

#[cfg(test)]
mod tests {
   use std::{
      sync::Barrier,
      time::Duration,
   };

   use super::map;

   #[test]
   fn results_keep_the_order_of_the_items() {
      let items = (0..100_u64).collect::<Vec<_>>();
      let doubled = map(&items, 8, |item| {
         std::thread::sleep(Duration::from_micros(100 - item));
         item * 2
      });
      assert_eq!(
         doubled,
         items.iter().map(|item| item * 2).collect::<Vec<_>>()
      );
   }

   #[test]
   fn the_work_runs_at_the_same_time() {
      let together = Barrier::new(4);
      assert_eq!(
         map(&[1, 2, 3, 4], 4, |item| {
            together.wait();
            *item
         }),
         [1, 2, 3, 4]
      );
   }

   #[test]
   fn few_items_and_one_thread_work_too() {
      assert!(map(&[] as &[u8], 8, |item| *item).is_empty());
      assert_eq!(map(&[7], 8, |item| *item), [7]);
      assert_eq!(map(&[7, 8, 9], 1, |item| *item), [7, 8, 9]);
      assert_eq!(map(&[7, 8, 9], 0, |item| *item), [7, 8, 9]);
   }
}
