use std::{
   cell::RefCell,
   thread::LocalKey,
};

use crate::{
   app,
   screen::{
      Shown,
      Slot,
      place,
   },
   view::{
      Node,
      Part,
   },
};

pub struct Fixture {
   slot: Slot,
   tag:  u32,
   held: RefCell<Option<(Shown, Node)>>,
}

impl Fixture {
   #[must_use]
   pub const fn new(slot: Slot, tag: u32) -> Self {
      Self {
         slot,
         tag,
         held: RefCell::new(None),
      }
   }

   fn put(&self, look: &Part) {
      let placed = Node::new(self.tag, look)
         .and_then(|node| place(self.slot, &node).map(|shown| (shown, node)));
      match placed {
         Ok(both) => {
            self.held.replace(Some(both));
         },
         Err(why) => {
            app::note(&format!("nothing in {}: {}", self.slot.name(), why.name()));
         },
      }
   }

   fn draw(&self, look: &Part) {
      if let Some((_, node)) = self.held.borrow().as_ref()
         && let Err(why) = node.change(look)
      {
         app::warn(&format!(
            "{} didn't change: {}",
            self.slot.name(),
            why.name()
         ));
      }
   }
}

pub trait Fixed {
   fn show(&'static self, on: bool, look: impl FnOnce() -> Part);
   fn draw(&'static self, look: impl FnOnce() -> Part);
   fn is_shown(&'static self) -> bool;
}

impl Fixed for LocalKey<Fixture> {
   fn show(&'static self, on: bool, look: impl FnOnce() -> Part) {
      self.with(|fixture| {
         if !on {
            fixture.held.take();
            return;
         }
         let look = look();
         if fixture.held.borrow().is_some() {
            fixture.draw(&look);
         } else {
            fixture.put(&look);
         }
      });
   }

   fn draw(&'static self, look: impl FnOnce() -> Part) {
      self.with(|fixture| {
         if fixture.held.borrow().is_some() {
            fixture.draw(&look());
         }
      });
   }

   fn is_shown(&'static self) -> bool {
      self.with(|fixture| fixture.held.borrow().is_some())
   }
}
