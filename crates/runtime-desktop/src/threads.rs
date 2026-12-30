use std::{
   io,
   sync::mpsc::{
      self,
      Sender,
   },
   thread,
   time::{
      Duration,
      Instant,
   },
};

pub fn spawn(name: &str, work: impl FnOnce() + Send + 'static) -> io::Result<()> {
   let named = thread::Builder::new().name(name.to_owned());
   named.spawn(work).map(drop)
}

pub fn queue<T: Send + 'static>(
   name: &str,
   each: impl FnMut(T) + Send + 'static,
) -> io::Result<Sender<T>> {
   let (sender, items) = mpsc::channel();
   spawn(name, move || items.into_iter().for_each(each))?;
   Ok(sender)
}

pub fn wait_for<T>(patience: Duration, pause: Duration, find: impl Fn() -> Option<T>) -> Option<T> {
   let started = Instant::now();
   loop {
      let found = find();
      if found.is_some() || started.elapsed() >= patience {
         return found;
      }
      thread::sleep(pause);
   }
}

#[cfg(test)]
mod tests {
   use std::sync::mpsc;

   #[test]
   fn a_queue_works_off_its_items_in_order() {
      let (done, results) = mpsc::channel();
      let items = super::queue("velacord-test-queue", move |item: u32| {
         done
            .send((item, std::thread::current().name().map(str::to_owned)))
            .expect("somebody listens");
      })
      .expect("a thread");
      for item in 1..=3 {
         items.send(item).expect("the thread runs");
      }
      drop(items);
      let results: Vec<_> = results.iter().collect();
      let name = Some("velacord-test-queue".to_owned());
      assert_eq!(results, [(1, name.clone()), (2, name.clone()), (3, name)]);
   }
}
