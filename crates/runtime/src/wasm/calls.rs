use std::{
   pin::Pin,
   sync::{
      Arc,
      Mutex,
      MutexGuard,
      Weak,
      mpsc,
   },
   time::Duration,
};

use wasmtime::component::{
   Accessor,
   HasSelf,
   Resource,
};

use crate::wasm::{
   Exports,
   Guest,
   Shared,
   bindings::velacord::api::view::Touch,
   lock,
   places,
   session::{
      Call,
      Session,
   },
   trouble::Trouble,
};

#[derive(Clone)]
pub(crate) struct Target {
   session: Weak<Session>,
   tag:     u32,
}

impl Target {
   pub(crate) const fn new(session: Weak<Session>, tag: u32) -> Self {
      Self { session, tag }
   }

   pub(crate) fn reach(&self) -> Option<(Arc<Session>, u32)> {
      self.session.upgrade().map(|session| (session, self.tag))
   }

   pub(crate) fn session(&self) -> Weak<Session> {
      self.session.clone()
   }
}

pub(crate) fn touched(session: &Arc<Session>, tag: u32, touch: Touch) {
   session.run(Call::Touched {
      tag,
      touch,
      spot: places::here(),
      page: None,
   });
}

pub struct Entry<T> {
   pub(crate) id:     u64,
   pub(crate) target: Target,
   pub(crate) what:   T,
}

pub struct Registry<T>(Mutex<Vec<Entry<T>>>);

impl<T> Registry<T> {
   pub(crate) const fn new() -> Self {
      Self(Mutex::new(Vec::new()))
   }

   pub(crate) fn entries(&self) -> MutexGuard<'_, Vec<Entry<T>>> {
      lock(&self.0)
   }

   pub(crate) fn add(&self, id: u64, target: Target, what: T) {
      self.entries().push(Entry { id, target, what });
   }

   pub(crate) fn remove(&self, id: u64) -> Option<T> {
      let mut entries = self.entries();
      let at = entries.iter().position(|entry| entry.id == id)?;
      Some(entries.remove(at).what)
   }

   pub(crate) fn reach(&self, id: u64) -> Option<(Arc<Session>, u32)> {
      let entries = self.entries();
      entries.iter().find(|entry| entry.id == id)?.target.reach()
   }

   pub(crate) fn targets(&self, wanted: impl Fn(&T) -> bool) -> Vec<Target> {
      let entries = self.entries();
      let fitting = entries.iter().filter(|entry| wanted(&entry.what));
      fitting.map(|entry| entry.target.clone()).collect()
   }

   pub(crate) fn has(&self, wanted: impl Fn(&T) -> bool) -> bool {
      self.entries().iter().any(|entry| wanted(&entry.what))
   }
}

pub(crate) fn pass_along<T: Send + 'static>(
   accessor: &Accessor<Guest>,
   thing: T,
) -> wasmtime::Result<Resource<T>> {
   Ok(accessor.with(|mut access| access.get().table.push(thing))?)
}

pub(crate) type Answer<'call, R> =
   Pin<Box<dyn Future<Output = wasmtime::Result<R>> + Send + 'call>>;

pub(crate) fn ask<R: Send + 'static>(
   session: &Arc<Session>,
   most: Duration,
   call: impl for<'call> FnOnce(&'call Accessor<Guest>, Arc<Exports>) -> Answer<'call, R>
   + Send
   + 'static,
) -> Option<R> {
   let (answer, answered) = mpsc::channel();
   session.run(Call::Own(Box::new(move |accessor, exports| {
      Box::pin(async move {
         let given = call(accessor, exports).await?;
         if answer.send(given).is_err() {
            log::debug!("a plugin answered too late");
         }
         Ok(())
      })
   })));
   answered.recv_timeout(most).ok()
}

pub(crate) fn owner<T>(accessor: &Accessor<T, HasSelf<Guest>>) -> Arc<Shared> {
   accessor.with(|mut access| Arc::clone(&access.get().plugin))
}

impl Guest {
   pub(crate) fn target(&self, tag: u32) -> Target {
      Target::new(self.session.clone(), tag)
   }

   pub(crate) fn keep<T: Send + 'static>(&mut self, thing: T) -> Result<Resource<T>, Trouble> {
      self.table.push(thing).map_err(|_| Trouble::Failed)
   }

   pub(crate) fn release<T: 'static>(&mut self, thing: Resource<T>) -> wasmtime::Result<()> {
      self.table.delete(thing)?;
      Ok(())
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   fn nobody(tag: u32) -> Target {
      Target::new(Weak::new(), tag)
   }

   #[test]
   fn an_entry_leaves_under_its_number_only() {
      let registry = Registry::new();
      registry.add(1, nobody(10), "one");
      registry.add(2, nobody(20), "two");
      assert_eq!(registry.remove(3), None);
      assert_eq!(registry.remove(1), Some("one"));
      assert_eq!(registry.remove(1), None);
      assert!(registry.has(|what| *what == "two") && !registry.has(|what| *what == "one"));
   }

   #[test]
   fn targets_come_in_the_order_they_registered() {
      let registry = Registry::new();
      for tag in [3, 1, 2] {
         registry.add(u64::from(tag), nobody(tag), tag);
      }
      let tags = registry
         .targets(|tag| *tag != 1)
         .iter()
         .map(|target| target.tag)
         .collect::<Vec<_>>();
      assert_eq!(tags, [3, 2]);
   }

   #[test]
   fn a_plugin_that_is_gone_is_not_reached() {
      let registry = Registry::new();
      registry.add(7, nobody(1), ());
      assert!(registry.reach(7).is_none());
      assert!(registry.reach(8).is_none());
   }
}
