use std::sync::{
   Mutex,
   Weak,
   atomic::{
      AtomicBool,
      AtomicU64,
      Ordering,
   },
};

use super::plugins::{
   guarded,
   running,
};
use crate::{
   shared::held,
   wasm::{
      session::Session,
      wire,
   },
};

pub const OPS_NOT_SENT: [u32; 2] = [2, 6];

#[derive(Debug, PartialEq, Eq)]
pub enum SendVerdict {
   Pass,
   Drop,
   Replace(String),
}

#[derive(Clone)]
pub(crate) struct SendByPlugin {
   pub(crate) id:      u64,
   pub(crate) plugin:  String,
   pub(crate) op:      u32,
   pub(crate) session: Weak<Session>,
   pub(crate) tag:     u32,
}

static HOOKS: Mutex<Vec<SendByPlugin>> = Mutex::new(Vec::new());
static ANY: AtomicBool = AtomicBool::new(false);

fn change(change: impl FnOnce(&mut Vec<SendByPlugin>)) {
   let mut hooks = held(&HOOKS);
   change(&mut hooks);
   ANY.store(!hooks.is_empty(), Ordering::Release);
}

pub(crate) fn watch_sends(plugin: &str, op: u32, session: Weak<Session>, tag: u32) -> Option<u64> {
   static NEXT: AtomicU64 = AtomicU64::new(1);

   if OPS_NOT_SENT.contains(&op) {
      return None;
   }
   let hook = SendByPlugin {
      id: NEXT.fetch_add(1, Ordering::Relaxed),
      plugin: plugin.to_owned(),
      op,
      session,
      tag,
   };
   let id = hook.id;
   change(|hooks| hooks.push(hook));
   Some(id)
}

pub fn unwatch_sends(id: u64) {
   change(|hooks| hooks.retain(|hook| hook.id != id));
}

pub(crate) fn watches_sends(id: u64) -> bool {
   held(&HOOKS).iter().any(|hook| hook.id == id)
}

fn send_watchers_for(op: u32) -> Vec<SendByPlugin> {
   let hooks = held(&HOOKS);
   hooks.iter().filter(|hook| hook.op == op).cloned().collect()
}

#[must_use]
pub fn see_send(frame: &str) -> SendVerdict {
   #[derive(serde::Deserialize)]
   struct Frame {
      op: u32,
   }

   if !ANY.load(Ordering::Acquire) || running() {
      return SendVerdict::Pass;
   }
   let Ok(Frame { op }) = serde_json::from_str(frame) else {
      return SendVerdict::Pass;
   };
   let hooks = send_watchers_for(op);
   if hooks.is_empty() {
      return SendVerdict::Pass;
   }
   guarded(|| wire::rewrite_send(&hooks, op, frame)).unwrap_or(SendVerdict::Pass)
}

#[cfg(test)]
mod tests {
   use super::*;

   fn add(op: u32) -> Option<u64> {
      watch_sends("sends-test", op, Weak::new(), 7)
   }

   #[test]
   fn signing_in_and_resuming_stay_out_of_reach() {
      for op in OPS_NOT_SENT {
         assert_eq!(add(op), None);
         assert!(send_watchers_for(op).is_empty());
      }
   }

   #[test]
   fn a_hook_is_found_by_its_op_until_it_goes() {
      const OP: u32 = 9001;
      let ids = [add(OP), add(OP)].map(Option::unwrap);
      let found = send_watchers_for(OP);
      assert_eq!([found[0].id, found[1].id], ids);
      assert_eq!((&*found[0].plugin, found[0].tag), ("sends-test", 7));
      assert!(send_watchers_for(OP + 1).is_empty());
      unwatch_sends(ids[0]);
      assert!(!watches_sends(ids[0]) && watches_sends(ids[1]));
      unwatch_sends(ids[1]);
      assert!(!watches_sends(ids[1]));
   }
}
