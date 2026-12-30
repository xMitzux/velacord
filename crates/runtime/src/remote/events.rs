use std::{
   collections::VecDeque,
   sync::Mutex,
};

use serde::Serialize;
use serde_json::value::{
   RawValue,
   to_raw_value,
};

use super::{
   Reply,
   answer_json,
   enabled,
   value_in_query,
};
use crate::shared::held;

const MOST: usize = 256;
const SHOWN: usize = 50;

type Events = VecDeque<Box<RawValue>>;

static EVENTS: Mutex<Events> = Mutex::new(Events::new());

#[derive(Serialize)]
#[serde(tag = "source", rename_all = "camelCase")]
pub enum Trace<'a> {
   Gateway {
      event: &'a str,
      bytes: usize,
   },
   Http {
      method: &'a str,
      path:   &'a str,
      bytes:  usize,
   },
}

pub fn record(event: &impl Serialize) {
   if !enabled() {
      return;
   }
   match to_raw_value(event) {
      Ok(event) => add(&mut held(&EVENTS), event),
      Err(error) => log::warn!("debug shell: an entry can't be written as JSON: {error}"),
   }
}

fn add(events: &mut Events, event: Box<RawValue>) {
   events.truncate(MOST - 1);
   events.push_front(event);
}

pub fn empty_events() {
   held(&EVENTS).clear();
}

pub(super) fn recent(query: &str) -> Reply {
   let wanted = value_in_query(query, "match").unwrap_or_default();
   let limit = value_in_query(query, "limit").and_then(|limit| limit.parse().ok());
   let events = held(&EVENTS);
   let found = events.iter().filter(|event| event.get().contains(&wanted));
   answer_json(&found.take(limit.unwrap_or(SHOWN)).collect::<Vec<_>>())
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn only_the_newest_events_are_kept_newest_first() {
      let mut events = Events::new();
      for number in 0..MOST + 3 {
         add(&mut events, to_raw_value(&number).unwrap());
      }
      assert_eq!(events.len(), MOST);
      assert_eq!(events[0].get(), (MOST + 2).to_string());
      assert_eq!(events[MOST - 1].get(), "3");
   }
}
