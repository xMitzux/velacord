use std::{
   sync::{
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

use serde::Deserialize;

use crate::shared::held;

const TIME_TO_REDRAW: Duration = Duration::from_secs(2);

static LEAVING: Mutex<Vec<Leaving>> = Mutex::new(Vec::new());
static ANY: AtomicBool = AtomicBool::new(false);

struct Leaving {
   message: u64,
   told:    Option<Instant>,
}

impl Leaving {
   fn is_over(&self, now: Instant) -> bool {
      self
         .told
         .is_some_and(|told| now.saturating_duration_since(told) >= TIME_TO_REDRAW)
   }
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Named {
   id:  String,
   ids: Vec<String>,
}

impl Named {
   fn read(data: &str) -> Vec<u64> {
      let named = serde_json::from_str::<Self>(data).unwrap_or_default();
      let ids = std::iter::once(&named.id).chain(&named.ids);
      ids.filter_map(|id| id.parse().ok()).collect()
   }
}

fn change(data: &str, leaves: bool) -> bool {
   let named = Named::read(data);
   let mut leaving = held(&LEAVING);
   let before = leaving.len();
   leaving.retain(|gone| !named.contains(&gone.message));
   let mut changed = leaving.len() != before;
   if leaves {
      changed |= !named.is_empty();
      leaving.extend(named.into_iter().map(|message| Leaving { message, told: None }));
   }
   ANY.store(!leaving.is_empty(), Ordering::Release);
   changed
}

pub(super) fn queued(event: &str, data: &str) {
   let leaves = event.starts_with("MESSAGE_DELETE");
   let comes_back = event == "MESSAGE_CREATE" && ANY.load(Ordering::Acquire);
   if (leaves || comes_back)
      && change(data, leaves)
      && let Some(platform) = crate::platform()
   {
      platform.messages_changed();
   }
}

pub(super) fn given(event: &str, data: &str) {
   if ANY.load(Ordering::Acquire) && event.starts_with("MESSAGE_DELETE") {
      let named = Named::read(data);
      let now = Instant::now();
      for gone in held(&LEAVING).iter_mut().filter(|gone| named.contains(&gone.message)) {
         gone.told.get_or_insert(now);
      }
   }
}

pub fn is_leaving(message: u64) -> bool {
   ANY.load(Ordering::Acquire) && is_leaving_at(message, Instant::now())
}

fn is_leaving_at(message: u64, now: Instant) -> bool {
   let mut leaving = held(&LEAVING);
   leaving.retain(|gone| !gone.is_over(now));
   ANY.store(!leaving.is_empty(), Ordering::Release);
   leaving.iter().any(|gone| gone.message == message)
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn a_message_is_gone_until_discord_has_redrawn_or_it_comes_back() {
      let redrawn = || Instant::now() + TIME_TO_REDRAW;
      queued("MESSAGE_CREATE", r#"{"id":"1"}"#);
      assert!(!is_leaving(1));

      queued("MESSAGE_DELETE", r#"{"id":"1","channel_id":"9"}"#);
      assert!(is_leaving_at(1, redrawn()) && !is_leaving(9));
      given("MESSAGE_DELETE", r#"{"id":"1","channel_id":"9"}"#);
      assert!(is_leaving(1));
      assert!(!is_leaving_at(1, redrawn()));

      queued("MESSAGE_DELETE_BULK", r#"{"ids":["2","3"],"channel_id":"9"}"#);
      assert!(is_leaving(2) && is_leaving(3));
      queued("MESSAGE_CREATE", r#"{"id":"2","content":"back"}"#);
      assert!(!is_leaving(2) && is_leaving(3));
      given("MESSAGE_UPDATE", r#"{"id":"3"}"#);
      assert!(is_leaving_at(3, redrawn()));
      given("MESSAGE_DELETE_BULK", r#"{"ids":["2","3"]}"#);
      queued("MESSAGE_CREATE", r#"{"id":"3","content":"back"}"#);
      assert!(!is_leaving(3) && !ANY.load(Ordering::Acquire));

      queued("MESSAGE_DELETE", "not json");
      assert!(!ANY.load(Ordering::Acquire));
   }
}
