use std::{
   collections::HashSet,
   mem,
   sync::{
      LazyLock,
      OnceLock,
      PoisonError,
      RwLock,
      RwLockReadGuard,
      RwLockWriteGuard,
      mpsc::{
         self,
         Sender,
      },
   },
   thread,
};

use crate::{
   cache::{
      BoundedCache,
      batch,
   },
   detour::guarded,
};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum State {
   Outdated,
   #[default]
   Waiting,
   Settled,
}

#[derive(Default)]
struct Answer<V> {
   state: State,
   value: V,
}

type Known<V> = BoundedCache<Answer<V>>;

pub struct Answers<V: 'static, const MOST: usize = 2048> {
   thread: &'static str,
   find:   fn(Vec<u64>),
   known:  LazyLock<RwLock<Known<V>>>,
   asks:   OnceLock<Option<Sender<u64>>>,
}

impl<V: Default + PartialEq, const MOST: usize> Answers<V, MOST> {
   pub const fn new(thread: &'static str, find: fn(Vec<u64>)) -> Self {
      Self {
         thread,
         find,
         known: LazyLock::new(|| RwLock::new(BoundedCache::new(MOST))),
         asks: OnceLock::new(),
      }
   }

   fn known(&self) -> RwLockReadGuard<'_, Known<V>> {
      self.known.read().unwrap_or_else(PoisonError::into_inner)
   }

   fn change(&self) -> RwLockWriteGuard<'_, Known<V>> {
      self.known.write().unwrap_or_else(PoisonError::into_inner)
   }

   pub fn peek<T>(&self, id: u64, show: impl FnOnce(&V) -> T) -> Option<T> {
      self.known().get(id).map(|answer| show(&answer.value))
   }

   pub fn get<T>(&self, id: u64, show: impl FnOnce(&V) -> T) -> Option<T> {
      let known = self.known();
      let answer = known.get(id);
      let is_asked = answer.is_some_and(|answer| answer.state != State::Outdated);
      let shown = answer.map(|answer| show(&answer.value));
      drop(known);
      if !is_asked {
         self.ask(id);
      }
      shown
   }

   fn ask(&self, id: u64) {
      let mut known = self.change();
      match known.get(id).map(|answer| answer.state) {
         Some(State::Waiting | State::Settled) => return,
         Some(State::Outdated) => wait_for(&mut known, id),
         None => {
            known.insert(id, Answer::default());
         },
      }
      drop(known);
      self.send(id);
   }

   pub fn ask_again(&self, id: u64) -> bool {
      let mut known = self.change();
      let answer = known.get(id);
      let was_asked = answer.is_some_and(|answer| answer.state != State::Outdated);
      if was_asked {
         wait_for(&mut known, id);
      }
      drop(known);
      if was_asked {
         self.send(id);
      }
      was_asked
   }

   pub fn outdate(&self, on_screen: &HashSet<u64>) -> bool {
      let mut known = self.change();
      known.renew_all(|answer| answer.state = State::Outdated);
      let again = known.keys().filter(|id| on_screen.contains(id));
      let again = again.collect::<Vec<_>>();
      drop(known);
      for &id in &again {
         self.ask(id);
      }
      !again.is_empty()
   }

   pub fn forget(&self, id: Option<u64>) {
      let mut known = self.change();
      match id {
         Some(id) => {
            known.remove(id);
         },
         None => known.clear(),
      }
   }

   pub fn put(&self, id: u64, value: V) {
      let state = State::Settled;
      self.change().insert(id, Answer { state, value });
   }

   pub fn turn(&self, id: u64) -> Option<u64> {
      let known = self.known();
      let is_waiting = known.get(id)?.state == State::Waiting;
      known.revision(id).filter(|_| is_waiting)
   }

   pub fn settle(&self, id: u64, turn: u64, value: V) -> bool {
      self.replace(id, turn, State::Settled, value)
   }

   pub fn show_for_now(&self, id: u64, turn: u64, value: V) -> bool {
      self.replace(id, turn, State::Waiting, value)
   }

   fn replace(&self, id: u64, turn: u64, state: State, value: V) -> bool {
      let mut known = self.change();
      let waiting = known
         .unchanged(id, turn)
         .filter(|answer| answer.state == State::Waiting);
      let is_new = waiting.is_some_and(|answer| {
         answer.state = state;
         mem::replace(&mut answer.value, value) != answer.value
      });
      drop(known);
      is_new
   }

   pub fn send(&self, id: u64) {
      let asks = self.asks.get_or_init(|| self.start()).as_ref();
      if asks.is_none_or(|asks| asks.send(id).is_err()) {
         self.forget(Some(id));
      }
   }

   fn start(&self) -> Option<Sender<u64>> {
      let (asks, asked) = mpsc::channel();
      let find = self.find;
      let work = move || {
         while let Ok(first) = asked.recv() {
            guarded(|| find(batch(first, &asked)));
         }
      };
      let thread = thread::Builder::new().name(self.thread.to_owned());
      let started = thread.spawn(work);
      started
         .inspect_err(|err| log::warn!("{}: {err}", self.thread))
         .is_ok()
         .then_some(asks)
   }
}

fn wait_for<V>(known: &mut Known<V>, id: u64) {
   if let Some(answer) = known.renew(id) {
      answer.state = State::Waiting;
   }
}

#[cfg(test)]
mod tests {
   use std::{
      sync::Mutex,
      time::{
         Duration,
         Instant,
      },
   };

   use super::*;
   use crate::switches::locked;

   type Numbers = Answers<u32, 4>;

   const fn silent() -> Numbers {
      Answers::new("test-silent", |_| {})
   }

   #[test]
   fn an_id_is_asked_once_and_shown_when_it_is_settled() {
      let numbers = silent();
      assert_eq!(numbers.get(1, |&number| number), None);
      let turn = numbers.turn(1).unwrap();
      assert_eq!(numbers.get(1, |&number| number), Some(0));
      assert_eq!(numbers.turn(1), Some(turn));
      assert!(numbers.settle(1, turn, 7));
      assert_eq!(numbers.get(1, |&number| number), Some(7));
      assert_eq!(numbers.turn(1), None);
      assert!(!numbers.settle(1, turn, 8));
      assert_eq!(numbers.peek(1, |&number| number), Some(7));
   }

   #[test]
   fn the_same_answer_changes_nothing() {
      let numbers = silent();
      numbers.put(1, 7);
      assert!(numbers.ask_again(1));
      let turn = numbers.turn(1).unwrap();
      assert!(!numbers.settle(1, turn, 7));
      assert_eq!(numbers.turn(1), None);
   }

   #[test]
   fn the_last_answer_stays_until_the_next_one_comes() {
      let numbers = silent();
      numbers.put(1, 7);
      assert!(numbers.ask_again(1));
      let first = numbers.turn(1).unwrap();
      assert_eq!(numbers.peek(1, |&number| number), Some(7));
      assert!(numbers.show_for_now(1, first, 8));
      assert_eq!(numbers.turn(1), Some(first));
      assert!(numbers.ask_again(1));
      assert!(!numbers.settle(1, first, 9));
      assert_eq!(numbers.peek(1, |&number| number), Some(8));
   }

   #[test]
   fn outdated_answers_are_asked_when_they_are_seen_again() {
      let numbers = silent();
      numbers.put(1, 7);
      numbers.put(2, 8);
      assert!(numbers.outdate(&HashSet::from([2, 3])));
      assert_eq!(numbers.turn(1), None);
      assert!(numbers.turn(2).is_some());
      assert_eq!(numbers.peek(3, |&number| number), None);
      assert!(!numbers.ask_again(1));
      assert_eq!(numbers.get(1, |&number| number), Some(7));
      assert!(numbers.turn(1).is_some());
      assert!(!numbers.outdate(&HashSet::new()));
   }

   #[test]
   fn a_forgotten_answer_is_not_shown() {
      let numbers = silent();
      numbers.put(1, 7);
      numbers.put(2, 8);
      numbers.forget(Some(1));
      assert!(!numbers.ask_again(1));
      assert_eq!(numbers.peek(1, |&number| number), None);
      numbers.forget(None);
      assert_eq!(numbers.peek(2, |&number| number), None);
   }

   #[test]
   fn the_thread_gets_every_id_even_after_a_panic() {
      static SEEN: Mutex<Vec<u64>> = Mutex::new(Vec::new());
      static NUMBERS: Numbers = Answers::new("test-answers", |ids| {
         locked(&SEEN).extend(&ids);
         assert!(!ids.contains(&1), "on purpose");
      });

      let start = Instant::now();
      for id in [1, 2] {
         NUMBERS.get(id, |_| ());
         while !locked(&SEEN).contains(&id) {
            assert!(start.elapsed() < Duration::from_secs(10));
            thread::sleep(Duration::from_millis(1));
         }
      }
   }
}
