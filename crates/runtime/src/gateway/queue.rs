use std::{
   sync::{
      Arc,
      Mutex,
      atomic::{
         AtomicBool,
         Ordering,
      },
   },
   time::{
      Duration,
      Instant,
   },
};

use phoenix_sigs::registry::EventNumber;

use super::{
   GATEWAY,
   accounts,
   calls::Call,
   gateway,
   leaving,
};
use crate::shared::held;

const WAITS: Duration = Duration::from_mins(30);
const STAYS: Duration = Duration::from_mins(1);

struct Queued {
   event:   EventNumber,
   data:    Arc<str>,
   account: Option<u64>,
   since:   Instant,
   given:   Vec<usize>,
}

static QUEUE: Mutex<Vec<Queued>> = Mutex::new(Vec::new());
static WAITING: AtomicBool = AtomicBool::new(false);

impl Queued {
   fn counts_for(&self) -> Duration {
      if self.given.is_empty() { WAITS } else { STAYS }
   }

   fn is_new_to(&self, store: usize) -> bool {
      !self.given.contains(&store)
   }

   fn give(&mut self, store: usize, account: Option<u64>) -> Option<(EventNumber, Arc<str>)> {
      if !self.is_new_to(store) || !accounts::meant_for(self.account, account) {
         return None;
      }
      self.given.push(store);
      Some((self.event, Arc::clone(&self.data)))
   }
}

pub fn enqueue(event: EventNumber, data: String) {
   line_up_for(event, data, None);
}

pub fn line_up_for(event: EventNumber, data: String, only: Option<u64>) {
   if let Some(gateway) = GATEWAY.get() {
      leaving::queued(gateway.name(event), &data);
   }
   let mut queue = held(&QUEUE);
   queue.push(Queued {
      event,
      data: data.into(),
      account: only,
      since: Instant::now(),
      given: Vec::new(),
   });
   WAITING.store(true, Ordering::Release);
}

fn due(store: usize, account: impl FnOnce() -> Option<u64>) -> Vec<(EventNumber, Arc<str>)> {
   let needs_account = |queued: &Queued| queued.account.is_some() && queued.is_new_to(store);
   let account = if held(&QUEUE).iter().any(needs_account) {
      account()
   } else {
      None
   };
   let mut queue = held(&QUEUE);
   queue.retain(|queued| queued.since.elapsed() < queued.counts_for());
   WAITING.store(!queue.is_empty(), Ordering::Release);
   let due = queue
      .iter_mut()
      .filter_map(|queued| queued.give(store, account));
   due.collect()
}

pub(super) fn flush(call: Call) {
   if !WAITING.load(Ordering::Acquire) {
      return;
   }
   for (event, data) in due(call.store.addr(), || accounts::of(call.store)) {
      let name = gateway().name(event);
      if !call.deliver(event, &data) {
         log::warn!("Discord didn't want {name} from the queue");
      }
      if accounts::on_screen(call.store, name) {
         leaving::given(name, &data);
      }
   }
}

#[cfg(test)]
mod tests {
   use phoenix_sigs::registry::{
      EventRow,
      EventTable,
   };

   use super::*;

   fn event() -> EventNumber {
      let entry = EventRow {
         name:    "TEST".to_owned(),
         handler: 0,
         slots:   Vec::new(),
      };
      EventTable::from_entries(vec![entry]).id("TEST").unwrap()
   }

   #[test]
   fn every_store_gets_a_change_once_and_only_for_its_account() {
      let given = |store: usize, account: Option<u64>| {
         let due = due(store, || account);
         due.into_iter()
            .map(|(_, data)| data.to_string())
            .collect::<Vec<_>>()
      };
      enqueue(event(), "all".to_owned());
      line_up_for(event(), "eleven".to_owned(), Some(11));
      assert_eq!(given(1, Some(22)), ["all"]);
      assert_eq!(given(1, Some(11)), ["eleven"]);
      assert_eq!(given(2, None), ["all", "eleven"]);
      assert!(given(2, Some(11)).is_empty());

      let old = |age: Duration| {
         for queued in &mut *held(&QUEUE) {
            queued.since = Instant::now().checked_sub(age).unwrap();
         }
      };
      line_up_for(event(), "waits".to_owned(), Some(33));
      old(STAYS);
      assert_eq!(given(3, Some(44)), Vec::<String>::new());
      assert_eq!(held(&QUEUE).len(), 1);
      assert!(WAITING.load(Ordering::Acquire));
      old(WAITS);
      assert!(given(3, Some(33)).is_empty());
      assert!(!WAITING.load(Ordering::Acquire));
   }
}
