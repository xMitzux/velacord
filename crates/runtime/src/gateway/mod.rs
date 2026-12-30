mod accounts;
mod calls;
mod leaving;
mod plugins;
mod queue;
mod rewrites;
mod sends;

use std::{
   collections::BTreeSet,
   sync::{
      OnceLock,
      atomic::{
         AtomicBool,
         AtomicUsize,
         Ordering,
      },
   },
};

pub use calls::{
   dispatch,
   redirect_entry_or_call,
};
pub use leaving::is_leaving;
use phoenix_hook::image::Image;
use phoenix_sigs::{
   EventHandler,
   HANDLER_PLACE,
   index::Isa,
   registry::{
      EventNumber,
      EventTable,
   },
};
pub use plugins::{
   intercept,
   look_for_early_delete,
   observe,
};
pub use queue::{
   enqueue,
   line_up_for,
};
pub use rewrites::{
   EventVerdict,
   event_verdict,
};
pub use sends::{
   OPS_NOT_SENT,
   SendVerdict,
   see_send,
   unwatch_sends,
};
pub(crate) use sends::{
   SendByPlugin,
   watch_sends,
   watches_sends,
};

use crate::Error;

struct Slot {
   original: AtomicUsize,
   heard:    AtomicBool,
}

struct Gateway {
   registry: EventTable,
   slots:    Vec<Slot>,
   ok:       usize,
}

static GATEWAY: OnceLock<Gateway> = OnceLock::new();

fn gateway() -> &'static Gateway {
   GATEWAY
      .get()
      .expect("the registry is swapped before anything uses it")
}

unsafe fn handler_at(address: usize) -> EventHandler {
   unsafe { std::mem::transmute(address) }
}

impl Gateway {
   fn new(registry: EventTable, ok: usize) -> Self {
      let slots = registry.iter().map(|(_, entry)| {
         Slot {
            original: AtomicUsize::new(entry.handler),
            heard:    AtomicBool::new(false),
         }
      });
      Self {
         slots: slots.collect(),
         registry,
         ok,
      }
   }

   fn name(&self, event: EventNumber) -> &str {
      &self.registry.entry(event).name
   }

   fn original(&self, event: EventNumber) -> EventHandler {
      let address = self.slots[event.index()].original.load(Ordering::Acquire);
      unsafe { handler_at(address) }
   }

   fn is_heard(&self, event: EventNumber) -> bool {
      self.slots[event.index()].heard.load(Ordering::Acquire)
   }

   fn hear(&self, event: EventNumber, on: bool) -> bool {
      let heard = &self.slots[event.index()].heard;
      heard.swap(on, Ordering::AcqRel) != on
   }
}

pub fn swap(image: &Image<'static>, registry: EventTable) -> Result<&'static EventTable, Error> {
   let ok = registry
      .word_for_ok(image, Isa::HOST)
      .and_then(|ok| usize::try_from(ok).map_err(|error| error.to_string()))
      .map_err(|problem| format!("events: what a handler says when it's done: {problem}"))?;
   GATEWAY
      .set(Gateway::new(registry, ok))
      .map_err(|_| Error::AlreadyStarted)?;
   let gateway = gateway();
   if let Some(kept) = event(crate::wasm::events::KEPT_EVENT) {
      gateway.hear(kept, true);
   }
   let entries = gateway.registry.entries().iter();
   let (owners, writes): (Vec<_>, Vec<_>) = entries
      .flat_map(|entry| entry.slots.iter().map(move |slot| (entry, slot)))
      .map(|(entry, slot)| (entry, (slot + HANDLER_PLACE, calls::entry())))
      .unzip();
   let replaced = unsafe { image.exchange_words(&writes) }?;
   let mut pairs = owners.into_iter().zip(replaced);
   match pairs.find(|(entry, found)| entry.handler != *found) {
      Some((entry, found)) => {
         let (event, expected) = (&entry.name, entry.handler);
         let problem =
            format!("{event}: its place holds {found:#x} now, before it was {expected:#x}");
         Err(problem.into())
      },
      None => Ok(&gateway.registry),
   }
}

pub fn event(name: &str) -> Option<EventNumber> {
   GATEWAY.get()?.registry.id(name)
}

pub fn listened(event: EventNumber) -> bool {
   GATEWAY.get().is_some_and(|gateway| gateway.is_heard(event))
}

pub fn install(event: EventNumber) {
   if gateway().hear(event, true) {
      log::info!("hooked {}", gateway().name(event));
   }
}

pub fn uninstall(event: EventNumber) {
   if gateway().hear(event, false) {
      log::info!("unhooked {}", gateway().name(event));
   }
}

pub fn handler_before(name: &str) -> Option<usize> {
   let gateway = GATEWAY.get()?;
   let event = gateway.registry.id(name)?;
   Some(gateway.registry.entry(event).handler)
}

#[must_use]
pub fn handlers() -> Vec<usize> {
   let entries = GATEWAY.get().map(|gateway| gateway.registry.entries());
   let handlers = entries.into_iter().flatten().map(|entry| entry.handler);
   Vec::from_iter(handlers.collect::<BTreeSet<_>>())
}

pub fn pass_to_handler(handler: usize, trampoline: usize) {
   let Some(gateway) = GATEWAY.get() else {
      return;
   };
   for (entry, slot) in gateway.registry.entries().iter().zip(&gateway.slots) {
      if entry.handler == handler {
         slot.original.store(trampoline, Ordering::Release);
      }
   }
}
