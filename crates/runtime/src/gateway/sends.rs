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
      sends,
      session::Session,
   },
};

pub const BLOCKED_SEND_OPS: [u32; 2] = [2, 6];

#[derive(Debug, PartialEq, Eq)]
pub enum SendAction {
   Pass,
   Drop,
   Replace(String),
}

#[derive(Clone)]
pub(crate) struct WasmSend {
   pub(crate) id:      u64,
   pub(crate) plugin:  String,
   pub(crate) op:      u32,
   pub(crate) session: Weak<Session>,
   pub(crate) tag:     u32,
}

static HOOKS: Mutex<Vec<WasmSend>> = Mutex::new(Vec::new());
static ANY: AtomicBool = AtomicBool::new(false);

fn change(change: impl FnOnce(&mut Vec<WasmSend>)) {
   let mut hooks = held(&HOOKS);
   change(&mut hooks);
   ANY.store(!hooks.is_empty(), Ordering::Release);
}

pub(crate) fn register_send_hook(
   plugin: &str,
   op: u32,
   session: Weak<Session>,
   tag: u32,
) -> Option<u64> {
   static NEXT: AtomicU64 = AtomicU64::new(1);

   if BLOCKED_SEND_OPS.contains(&op) {
      return None;
   }
   let hook = WasmSend {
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

pub fn unregister_send_hook(id: u64) {
   change(|hooks| hooks.retain(|hook| hook.id != id));
}

pub(crate) fn send_hook_registered(id: u64) -> bool {
   held(&HOOKS).iter().any(|hook| hook.id == id)
}

fn matching_send_hooks(op: u32) -> Vec<WasmSend> {
   let hooks = held(&HOOKS);
   hooks.iter().filter(|hook| hook.op == op).cloned().collect()
}

#[must_use]
pub fn observe_send(frame: &str) -> SendAction {
   #[derive(serde::Deserialize)]
   struct Frame {
      op: u32,
   }

   if !ANY.load(Ordering::Acquire) || running() {
      return SendAction::Pass;
   }
   let Ok(Frame { op }) = serde_json::from_str(frame) else {
      return SendAction::Pass;
   };
   let hooks = matching_send_hooks(op);
   if hooks.is_empty() {
      return SendAction::Pass;
   }
   guarded(|| sends::intercept_gateway_send(&hooks, op, frame)).unwrap_or(SendAction::Pass)
}

#[cfg(test)]
mod tests {
   use super::*;

   fn add(op: u32) -> Option<u64> {
      register_send_hook("sends-test", op, Weak::new(), 7)
   }

   #[test]
   fn signing_in_and_resuming_stay_out_of_reach() {
      for op in BLOCKED_SEND_OPS {
         assert_eq!(add(op), None);
         assert!(matching_send_hooks(op).is_empty());
      }
   }

   #[test]
   fn a_hook_is_found_by_its_op_until_it_goes() {
      const OP: u32 = 9001;
      let ids = [add(OP), add(OP)].map(Option::unwrap);
      let found = matching_send_hooks(OP);
      assert_eq!([found[0].id, found[1].id], ids);
      assert_eq!((&*found[0].plugin, found[0].tag), ("sends-test", 7));
      assert!(matching_send_hooks(OP + 1).is_empty());
      unregister_send_hook(ids[0]);
      assert!(!send_hook_registered(ids[0]) && send_hook_registered(ids[1]));
      unregister_send_hook(ids[1]);
      assert!(!send_hook_registered(ids[1]));
   }
}
