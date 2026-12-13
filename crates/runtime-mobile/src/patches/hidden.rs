use std::{
   collections::HashSet,
   sync::atomic::{
      AtomicU64,
      Ordering,
   },
};

use phoenix_ui_mobile::{
   Op,
   get_prop,
   prop,
};
use phoenix_wire::Value;

use crate::patches::{
   ACTIVE,
   HIDDEN,
   Patches,
   SlotKind,
   aids,
   patches,
   targets::Target,
   worker::{
      Job,
      queue,
   },
};

pub fn hide(plugin: String, aid: String) -> u64 {
   static NEXT: AtomicU64 = AtomicU64::new(1);
   let handle = NEXT.fetch_add(1, Ordering::Relaxed);
   ACTIVE.store(true, Ordering::Release);
   let mut state = patches();
   *state.hidden.entry(aid.clone()).or_default() += 1;
   state.hidden_entries.push((handle, plugin, aid));
   drop(state);
   queue(Job::RefreshHidden);
   handle
}

pub fn unhide(handle: u64) {
   let mut state = patches();
   let Some(pos) = state
      .hidden_entries
      .iter()
      .position(|(id, ..)| *id == handle)
   else {
      return;
   };
   let (_, _, aid) = state.hidden_entries.remove(pos);
   if let Some(count) = state.hidden.get_mut(&aid) {
      *count = count.saturating_sub(1);
      if *count == 0 {
         state.hidden.remove(&aid);
      }
   }
   drop(state);
   queue(Job::RefreshHidden);
}

impl Patches {
   fn hide_root(&self, mut id: i32) -> i32 {
      for _ in 0..4 {
         let Some(parent) = self.mirror.parent(id) else {
            break;
         };
         if self.mirror.accessibility_id(parent).is_some() || self.mirror.kids(parent).len() != 1 {
            break;
         }
         id = parent;
      }
      id
   }

   pub fn gif_tab_selected(&self) -> bool {
      self
         .mirror
         .nodes_with_id(aids::GIF_TAB)
         .into_iter()
         .any(|id| {
            self
               .mirror
               .props(id)
               .and_then(|props| get_prop(props, prop!("accessibilitySelected")))
               == Some(&Value::Bool(true))
         })
   }

   pub fn reconcile_hidden(&mut self) -> Vec<Op> {
      let gif_slots = self
         .slots
         .iter()
         .filter(|slot| slot.kind == SlotKind::Target(Target::GifPicker))
         .flat_map(|slot| slot.roots.iter().copied())
         .collect::<HashSet<_>>();
      if self.hidden.is_empty() && self.hidden_nodes.is_empty() && gif_slots.is_empty() {
         return Vec::new();
      }
      let mut desired = HashSet::new();
      for aid in self.hidden.keys() {
         for id in self.mirror.nodes_with_id(aid) {
            desired.insert(self.hide_root(id));
         }
      }
      if !self.gif_tab_selected() {
         desired.extend(&gif_slots);
      }
      let mut ops = Vec::new();
      for &id in &desired {
         if !self.hidden_nodes.contains(&id) {
            ops.push(Op::Update {
               id,
               props: vec![(HIDDEN, Value::Bool(true))],
            });
         }
      }
      for &id in &self.hidden_nodes {
         if !desired.contains(&id) && (self.mirror.exists(id) || gif_slots.contains(&id)) {
            ops.push(Op::Update {
               id,
               props: vec![(HIDDEN, Value::Bool(false))],
            });
         }
      }
      self.hidden_nodes = desired;
      ops
   }
}
