use std::{
   collections::HashMap,
   sync::{
      LazyLock,
      Mutex,
   },
   time::{
      Duration,
      Instant,
   },
};

use phoenix_runtime::ChoiceSpec;

use crate::switches::locked;

const FRESH: Duration = Duration::from_millis(500);
const CLOSED_AFTER: Duration = Duration::from_millis(700);
const MOST: usize = 256;

pub(super) type Key = (u64, u64);

#[derive(Default)]
struct Answers<V> {
   kept:   HashMap<Key, V>,
   recent: HashMap<Key, (V, Instant)>,
   round:  u64,
}

static SHOWN: LazyLock<Mutex<Answers<bool>>> = LazyLock::new(Mutex::default);
static ROWS: LazyLock<Mutex<Answers<Vec<ChoiceSpec>>>> = LazyLock::new(Mutex::default);

impl<V: Clone> Answers<V> {
   fn fresh(&self, key: Key, now: Instant) -> Option<V> {
      let (answer, since) = self.recent.get(&key)?;
      is_fresh(*since, now).then(|| answer.clone())
   }

   fn remember(&mut self, key: Key, answer: V, now: Instant) {
      if self.recent.len() >= MOST {
         self.recent.retain(|_, (_, since)| is_fresh(*since, now));
      }
      if self.recent.len() >= MOST {
         let oldest = self.recent.iter().min_by_key(|(_, (_, since))| *since);
         if let Some(oldest) = oldest.map(|(key, _)| *key) {
            self.recent.remove(&oldest);
         }
      }
      self.recent.insert(key, (answer, now));
   }

   fn thaw(&mut self, target: Option<u64>) {
      match target {
         Some(target) => self.kept.retain(|key, _| key.1 != target),
         None => self.kept.clear(),
      }
   }

   fn forget(&mut self, target: Option<u64>) {
      self.round = self.round.wrapping_add(1);
      match target {
         Some(target) => self.recent.retain(|key, _| key.1 != target),
         None => self.recent.clear(),
      }
      self.thaw(target);
   }
}

fn is_fresh(since: Instant, now: Instant) -> bool {
   now.duration_since(since) < FRESH
}

fn asked<V: Clone>(
   answers: &Mutex<Answers<V>>,
   key: Key,
   now: Instant,
   ask: impl FnOnce() -> Option<V>,
) -> Option<V> {
   let round = {
      let held = locked(answers);
      if let Some(answer) = held.fresh(key, now) {
         return Some(answer);
      }
      held.round
   };
   let answer = ask();
   let mut held = locked(answers);
   match answer {
      Some(answer) => {
         if held.round == round {
            held.remember(key, answer.clone(), now);
         }
         Some(answer)
      },
      None => held.recent.get(&key).map(|(answer, _)| answer.clone()),
   }
}

pub(super) fn shown(key: Key, ask: impl FnOnce() -> Option<bool>) -> bool {
   if let Some(kept) = locked(&SHOWN).kept.get(&key) {
      return *kept;
   }
   let is_shown = asked(&SHOWN, key, Instant::now(), ask).unwrap_or_default();
   locked(&SHOWN).kept.insert(key, is_shown);
   is_shown
}

pub(super) fn rows(
   key: Key,
   ask: impl FnOnce() -> Option<Vec<ChoiceSpec>>,
) -> Option<Vec<ChoiceSpec>> {
   asked(&ROWS, key, Instant::now(), ask)
}

pub(super) fn kept_rows(key: Key) -> Option<Vec<ChoiceSpec>> {
   locked(&ROWS).kept.get(&key).cloned()
}

pub(super) fn keep_rows(key: Key, rows: Vec<ChoiceSpec>) {
   locked(&ROWS).kept.insert(key, rows);
}

pub(super) fn forget_all() {
   locked(&SHOWN).forget(None);
   locked(&ROWS).forget(None);
}

pub(super) fn forget(target: u64) {
   locked(&SHOWN).forget(Some(target));
   locked(&ROWS).forget(Some(target));
}

pub fn thaw(target: Option<u64>) {
   locked(&SHOWN).thaw(target);
   locked(&ROWS).thaw(target);
}

struct OpenMenu {
   target:  u64,
   built:   Instant,
   changed: bool,
}

static OPEN: Mutex<Option<OpenMenu>> = Mutex::new(None);

impl OpenMenu {
   fn is_still(&self, target: u64, now: Instant) -> bool {
      let was_closed = now.duration_since(self.built) > CLOSED_AFTER;
      self.target == target && !(self.changed && was_closed)
   }

   fn open(menu: &mut Option<Self>, target: u64, built: Instant) -> bool {
      let same = menu.take().filter(|menu| menu.is_still(target, built));
      let changed = same.as_ref().is_some_and(|menu| menu.changed);
      *menu = Some(Self {
         target,
         built,
         changed,
      });
      same.is_none()
   }
}

pub(super) fn menu_built(target: u64) {
   let is_new = OpenMenu::open(&mut locked(&OPEN), target, Instant::now());
   if is_new {
      thaw(None);
      #[cfg(x86_desktop)]
      crate::dm_list::menu_opened();
   }
}

pub fn message_changed(message: u64) {
   if let Some(open) = locked(&OPEN).as_mut() {
      open.changed |= open.target == message;
   }
}

#[cfg(x86_desktop)]
pub fn new_menu() {
   *locked(&OPEN) = None;
   thaw(None);
}

#[cfg(test)]
mod tests {
   use super::*;

   const KEY: Key = (1, 2);

   #[test]
   fn an_answer_is_fresh_for_a_moment() {
      let answers = Mutex::new(Answers::default());
      let now = Instant::now();
      assert_eq!(asked(&answers, KEY, now, || None), None::<u32>);
      assert_eq!(asked(&answers, KEY, now, || Some(1)), Some(1));
      let soon = now + FRESH / 2;
      assert_eq!(
         asked(&answers, KEY, soon, || panic!("still fresh")),
         Some(1)
      );
      let later = now + FRESH;
      assert_eq!(asked(&answers, KEY, later, || None), Some(1));
      assert_eq!(asked(&answers, KEY, later, || Some(2)), Some(2));
   }

   #[test]
   fn an_answer_from_before_a_change_is_not_remembered() {
      let answers = Mutex::new(Answers::default());
      let now = Instant::now();
      let ask = || {
         locked(&answers).forget(None);
         Some(1)
      };
      assert_eq!(asked(&answers, KEY, now, ask), Some(1));
      assert!(locked(&answers).recent.is_empty());
   }

   #[test]
   fn only_so_many_answers_are_remembered() {
      let mut answers = Answers::default();
      let now = Instant::now();
      for at in 0..MOST as u64 {
         answers.remember((at, 0), at, now + Duration::from_micros(at));
      }
      let last = now + Duration::from_millis(1);
      answers.remember((9999, 0), 9999, last);
      assert_eq!(answers.recent.len(), MOST);
      assert_eq!(answers.fresh((0, 0), last), None);
      assert_eq!(answers.fresh((1, 0), last), Some(1));
      answers.remember(KEY, 7, now + FRESH * 3);
      assert_eq!(answers.recent.len(), 1);
   }

   #[test]
   fn a_target_is_forgotten_alone() {
      let mut answers = Answers::default();
      let now = Instant::now();
      for key in [KEY, (1, 3)] {
         answers.remember(key, 1, now);
         answers.kept.insert(key, 1);
      }
      answers.thaw(Some(2));
      assert_eq!((answers.kept.len(), answers.recent.len()), (1, 2));
      answers.forget(Some(3));
      assert_eq!((answers.kept.len(), answers.recent.len()), (0, 1));
      answers.forget(None);
      assert!(answers.recent.is_empty());
   }

   #[test]
   fn kept_rows_stay_until_their_target_thaws() {
      let target = 900_001;
      let key = (7, target);
      keep_rows(key, vec![ChoiceSpec::new("Later (4)", false)]);
      thaw(Some(target + 1));
      assert_eq!(kept_rows(key).map(|rows| rows.len()), Some(1));
      thaw(Some(target));
      assert_eq!(kept_rows(key), None);
   }

   #[test]
   fn a_menu_is_the_same_until_its_message_changed_and_it_was_closed() {
      let built = Instant::now();
      let open = |changed| {
         OpenMenu {
            target: 5,
            built,
            changed,
         }
      };
      let (soon, later) = (built + CLOSED_AFTER / 2, built + CLOSED_AFTER * 2);
      assert!(open(false).is_still(5, later));
      assert!(open(true).is_still(5, soon));
      assert!(!open(true).is_still(5, later));
      assert!(!open(false).is_still(6, soon));
   }
}
