use std::{
   cell::Cell,
   panic::{
      self,
      AssertUnwindSafe,
   },
};

use phoenix_sigs::registry::EventNumber;

use super::{
   GATEWAY,
   calls,
};
use crate::wasm::events::{
   self,
   Parsed,
   Rewritten,
};

thread_local! {
   static RUNNING: Cell<bool> = const { Cell::new(false) };
}

pub(super) fn running() -> bool {
   RUNNING.get()
}

pub(super) fn guarded<T>(work: impl FnOnce() -> T) -> Option<T> {
   let outer = RUNNING.replace(true);
   let done = panic::catch_unwind(AssertUnwindSafe(work));
   RUNNING.set(outer);
   if done.is_err() {
      log::error!("events: Velacord's part crashed, Discord gets the event unchanged");
   }
   done.ok()
}

pub(super) enum Before {
   Keep,
   Drop,
   Replace(String),
}

pub(super) struct Heard {
   event: EventNumber,
   name:  &'static str,
}

impl Heard {
   pub(super) fn now(event: EventNumber) -> Option<Self> {
      let gateway = GATEWAY.get()?;
      if !gateway.is_heard(event) || running() || crate::state().is_none() {
         return None;
      }
      let name = gateway.name(event);
      Some(Self { event, name })
   }

   pub(super) fn before(&self, data: &str) -> (Before, Option<Parsed>) {
      match guarded(|| events::before(self.event, self.name, data)) {
         Some(Rewritten::Dropped) => (Before::Drop, None),
         Some(Rewritten::Exchanged(json, read)) if json != data => (Before::Replace(json), read),
         Some(Rewritten::Kept(read) | Rewritten::Exchanged(_, read)) => (Before::Keep, read),
         None => (Before::Keep, None),
      }
   }

   pub(super) fn after(&self, data: &str, parsed: Option<Parsed>) {
      guarded(|| events::after(self.event, self.name, data, parsed));
   }
}

pub fn look_for_early_delete(channel_id: u64, message_id: u64) -> bool {
   let Some(heard) = super::event("MESSAGE_DELETE").and_then(Heard::now) else {
      return false;
   };
   let deleted = format!(r#"{{"id":"{message_id}","channel_id":"{channel_id}"}}"#);
   matches!(heard.before(&deleted), (Before::Drop, _))
}

pub fn intercept(event: EventNumber, data: &str) -> Option<String> {
   let heard = Heard::now(event)?;
   let (before, parsed) = heard.before(data);
   let changed = match before {
      Before::Replace(json) => Some(json),
      Before::Keep => None,
      Before::Drop => {
         log::warn!(
            "events: {} has to reach Discord, so it wasn't held back",
            heard.name
         );
         None
      },
   };
   heard.after(changed.as_deref().unwrap_or(data), parsed);
   changed
}

pub fn observe(event: EventNumber, data: &str) {
   if calls::active() || running() {
      return;
   }
   if let Some(heard) = Heard::now(event) {
      heard.after(data, None);
      return;
   }
   let name = GATEWAY.get().map(|gateway| gateway.name(event));
   if let Some(name) = name.filter(|name| events::keeps(name, data)) {
      guarded(|| events::keep(event, name, data));
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn a_panic_inside_a_hook_is_caught_and_leaves_the_outer_hook_running() {
      assert!(!running());
      let inner = guarded(|| {
         let failed: Option<()> = guarded(|| panic!("a hook fails here on purpose"));
         (failed.is_none(), running())
      });
      assert_eq!(inner, Some((true, true)));
      assert!(!running());
   }
}
