use std::{
   panic,
   sync::{
      LazyLock,
      atomic::{
         AtomicUsize,
         Ordering,
      },
   },
   thread,
};

const MOST_WORKERS: usize = 8;

static CORES: LazyLock<usize> =
   LazyLock::new(|| thread::available_parallelism().map_or(1, |cores| cores.get().min(MOST_WORKERS)));

pub fn cores() -> usize {
   *CORES
}

pub fn each<Item: Sync, Done: Send>(
   items: &[Item],
   workers: usize,
   work: impl Fn(&Item) -> Done + Sync,
) -> Vec<Done> {
   let next = AtomicUsize::new(0);
   let worker = || {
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
      let helpers: Vec<_> = (1..workers.min(items.len()).min(cores()))
         .filter_map(|_| thread::Builder::new().spawn_scoped(scope, worker).ok())
         .collect();
      let mut done = worker();
      for helper in helpers {
         done.extend(helper.join().unwrap_or_else(|err| panic::resume_unwind(err)));
      }
      done
   });
   done.sort_unstable_by_key(|(at, _)| *at);
   done.into_iter().map(|(_, done)| done).collect()
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn results_keep_the_order_of_the_items() {
      let items: Vec<usize> = (0..1000).collect();
      for workers in [0, 1, 3, 64] {
         assert_eq!(each(&items, workers, |item| item * 2), items.iter().map(|item| item * 2).collect::<Vec<_>>());
      }
      assert_eq!(each(&[], 4, |(): &()| ()), []);
   }
}
