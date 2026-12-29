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
   entry_detour_with_fallback,
};
pub use leaving::is_leaving;
use phoenix_hook::image::Image;
use phoenix_sigs::{
   GATEWAY_HANDLER_FIELD,
   GatewayHandler,
   index::Isa,
   registry::{
      EventNumber,
      EventTable,
   },
};
pub use plugins::{
   check_optimistic_delete,
   intercept,
   observe,
};
pub use queue::{
   enqueue,
   enqueue_for,
};
pub use rewrites::{
   EventVerdict,
   event_verdict,
};
pub use sends::{
   BLOCKED_SEND_OPS,
   SendVerdict,
   observe_send,
   unregister_send_hook,
};
pub(crate) use sends::{
   WasmSend,
   register_send_hook,
   send_hook_registered,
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

unsafe fn handler_at(address: usize) -> GatewayHandler {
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

   fn original(&self, event: EventNumber) -> GatewayHandler {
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
   let ok = registry.ok_word(image, Isa::HOST).map_err(Error::OkWord)?;
   let ok = usize::try_from(ok).map_err(|error| Error::OkWord(error.to_string()))?;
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
      .map(|(entry, slot)| (entry, (slot + GATEWAY_HANDLER_FIELD, calls::entry())))
      .unzip();
   let replaced = unsafe { image.swap_words(&writes) }?;
   let mut pairs = owners.into_iter().zip(replaced);
   match pairs.find(|(entry, found)| entry.handler != *found) {
      Some((entry, found)) => {
         Err(Error::SwapConflict {
            event: entry.name.clone(),
            expected: entry.handler,
            found,
         })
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

pub fn original_handler(name: &str) -> Option<usize> {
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

pub fn call_handler_through(handler: usize, trampoline: usize) {
   let Some(gateway) = GATEWAY.get() else {
      return;
   };
   for (entry, slot) in gateway.registry.entries().iter().zip(&gateway.slots) {
      if entry.handler == handler {
         slot.original.store(trampoline, Ordering::Release);
      }
   }
}
