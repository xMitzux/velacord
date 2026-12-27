use std::{
   mem,
   sync::Mutex,
   task::Waker,
};

use crate::shared::held;

enum State<T> {
   Open(Option<Waker>),
   Given(T),
   Over,
}

pub struct Answer<T> {
   state: Mutex<State<T>>,
}

impl<T> Default for Answer<T> {
   fn default() -> Self {
      Self {
         state: Mutex::new(State::Open(None)),
      }
   }
}

impl<T> Answer<T> {
   pub fn settle(&self, answer: T) -> bool {
      let mut state = held(&self.state);
      let State::Open(waiting) = &mut *state else {
         return false;
      };
      let waiting = waiting.take();
      *state = State::Given(answer);
      drop(state);
      if let Some(waiting) = waiting {
         waiting.wake();
      }
      true
   }

   pub(super) fn take(&self) -> Option<T> {
      let mut state = held(&self.state);
      if matches!(*state, State::Open(_)) {
         return None;
      }
      match mem::replace(&mut *state, State::Over) {
         State::Given(answer) => Some(answer),
         State::Open(_) | State::Over => None,
      }
   }

   pub(super) fn poll(&self, waker: &Waker) -> Option<T> {
      if let State::Open(waiting) = &mut *held(&self.state) {
         match waiting {
            Some(waiting) => waiting.clone_from(waker),
            None => *waiting = Some(waker.clone()),
         }
         return None;
      }
      self.take()
   }
}

#[cfg(test)]
pub mod tests {
   use std::{
      sync::{
         Arc,
         atomic::{
            AtomicUsize,
            Ordering,
         },
      },
      task::Wake,
   };

   use super::*;

   #[derive(Default)]
   pub struct Bell(AtomicUsize);

   impl Bell {
      pub fn rings(&self) -> usize {
         self.0.load(Ordering::Acquire)
      }
   }

   impl Wake for Bell {
      fn wake(self: Arc<Self>) {
         self.0.fetch_add(1, Ordering::AcqRel);
      }
   }

   #[test]
   fn the_first_answer_counts_and_wakes_whoever_asked_last() {
      let answer = Answer::default();
      let (first, last) = (Arc::new(Bell::default()), Arc::new(Bell::default()));
      for bell in [&first, &last, &last] {
         assert_eq!(answer.poll(&Arc::clone(bell).into()), None);
      }
      assert_eq!(answer.take(), None);
      assert!(answer.settle(1));
      assert!(!answer.settle(2));
      assert_eq!((first.rings(), last.rings()), (0, 1));
      assert_eq!(answer.poll(Waker::noop()), Some(1));
      assert_eq!(answer.poll(Waker::noop()), None);
      assert!(!answer.settle(3));
   }
}
