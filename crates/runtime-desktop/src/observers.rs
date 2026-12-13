use std::{
   ffi::c_void,
   mem,
   panic::{
      self,
      AssertUnwindSafe,
   },
   slice,
   sync::{
      OnceLock,
      PoisonError,
      RwLock,
      atomic::{
         AtomicBool,
         Ordering,
      },
   },
};

use phoenix_hook::image::Image;
use phoenix_runtime::gateway::{
   ObserverAction,
   observer_action,
};
use phoenix_sigs::locate::gateway::{
   self,
   ON_DISPATCH_SLOT,
};

use crate::located::LazyIndex;

type RegisterFn = unsafe extern "C" fn(*const c_void, *const u8, *const usize);

type OnDispatchFn = unsafe extern "C" fn(
   *const u8,
   *const u8,
   usize,
   *const u8,
   usize,
   *const c_void,
   *const c_void,
   usize,
);

const VTABLE_WORDS: usize = 16;
const ALIGN_SLOT: usize = 2;
const WORD: usize = mem::size_of::<usize>();

static REGISTER: OnceLock<RegisterFn> = OnceLock::new();
static SEGMENTS: OnceLock<Vec<(usize, usize)>> = OnceLock::new();
static OBSERVERS: RwLock<Observers> = RwLock::new(Observers {
   vtables:   Vec::new(),
   observers: Vec::new(),
});
static UNKNOWN: AtomicBool = AtomicBool::new(false);

struct Observers {
   vtables:   Vec<(usize, &'static [usize; VTABLE_WORDS])>,
   observers: Vec<(usize, OnDispatchFn)>,
}

pub fn install(image: &Image<'static>, ix: &LazyIndex<'_>) {
   let found = match crate::located::get("gateway::dispatch_observers", || {
      gateway::dispatch_observers(ix)
   }) {
      Ok(found) => found,
      Err(err) => {
         log::warn!("dispatch observers: {err}");
         return;
      },
   };
   let _ = SEGMENTS.set(
      image
         .segments
         .iter()
         .map(|segment| (segment.addr, segment.addr + segment.bytes.len()))
         .collect(),
   );
   if let Some(original) = unsafe {
      crate::hook::<RegisterFn>(
         image,
         found.register,
         register_detour as *const () as usize,
         "dispatch observers",
      )
   } {
      let _ = REGISTER.set(original);
      log::info!(
         "dispatch observers: hooked registration @ {:#x}",
         found.register
      );
   }
}

unsafe extern "C" fn register_detour(
   client: *const c_void,
   inner: *const u8,
   vtable: *const usize,
) {
   let Some(&original) = REGISTER.get() else {
      return;
   };
   let wrapped = panic::catch_unwind(AssertUnwindSafe(|| unsafe { wrap(inner, vtable) }))
      .unwrap_or_else(|_| {
         log::error!("dispatch observers: wrapping panicked");
         None
      });
   unsafe { original(client, inner, wrapped.unwrap_or(vtable)) }
}

unsafe fn wrap(inner: *const u8, vtable: *const usize) -> Option<*const usize> {
   let at = vtable as usize;
   let end = SEGMENTS
      .get()?
      .iter()
      .find(|&&(start, end)| (start..end).contains(&at))?
      .1;
   let words = ((end - at) / WORD).min(VTABLE_WORDS);
   if words <= ON_DISPATCH_SLOT / WORD {
      return None;
   }
   let original = unsafe { slice::from_raw_parts(vtable, words) };
   let this = inner as usize + (original[ALIGN_SLOT].saturating_sub(1) & !0xF) + 2 * WORD;
   let on_dispatch =
      unsafe { mem::transmute::<usize, OnDispatchFn>(original[ON_DISPATCH_SLOT / WORD]) };
   let mut observers = OBSERVERS.write().unwrap_or_else(PoisonError::into_inner);
   let copy = if let Some(&(_, copy)) = observers.vtables.iter().find(|&&(from, _)| from == at) {
      copy
   } else {
      let mut copy = [0; VTABLE_WORDS];
      copy[..words].copy_from_slice(original);
      copy[ON_DISPATCH_SLOT / WORD] = on_dispatch_detour as *const () as usize;
      let copy = &*Box::leak(Box::new(copy));
      observers.vtables.push((at, copy));
      copy
   };
   observers
      .observers
      .retain(|&(observer, _)| observer != this);
   observers.observers.push((this, on_dispatch));
   drop(observers);
   Some(copy.as_ptr())
}

unsafe extern "C" fn on_dispatch_detour(
   this: *const u8,
   event: *const u8,
   event_len: usize,
   data: *const u8,
   data_len: usize,
   store: *const c_void,
   effects: *const c_void,
   effects_len: usize,
) {
   let original = OBSERVERS
      .read()
      .unwrap_or_else(PoisonError::into_inner)
      .observers
      .iter()
      .find(|&&(observer, _)| observer == this as usize)
      .map(|&(_, on_dispatch)| on_dispatch);
   let Some(original) = original else {
      if !UNKNOWN.swap(true, Ordering::Relaxed) {
         log::error!("dispatch observers: an unregistered observer at {this:p} was skipped");
      }
      return;
   };
   let action = panic::catch_unwind(|| {
      if event.is_null() {
         return ObserverAction::Pass;
      }
      observer_action(unsafe { slice::from_raw_parts(event, event_len) }, data)
   })
   .unwrap_or(ObserverAction::Pass);
   let (data, data_len) = match &action {
      ObserverAction::Drop => return,
      ObserverAction::Replace(json) => (json.as_ptr(), json.len()),
      ObserverAction::Pass => (data, data_len),
   };
   unsafe {
      original(
         this,
         event,
         event_len,
         data,
         data_len,
         store,
         effects,
         effects_len,
      );
   }
}
