use std::{
   collections::HashMap,
   ffi::c_void,
   panic::{
      self,
      AssertUnwindSafe,
   },
   slice,
   sync::{
      LazyLock,
      OnceLock,
      PoisonError,
      RwLock,
   },
};

use phoenix_hook::image::Image;
use phoenix_runtime::gateway::{
   EventVerdict,
   event_verdict,
};
use phoenix_sigs::locate::gateway::{
   self,
   DISPATCH_SLOT,
};

use crate::{
   detour::{
      Original,
      address_of,
      function_at,
   },
   located::{
      self,
      LazyMap,
      OrWarn as _,
   },
   switches::Flag,
};

type RegisterCall = unsafe extern "C" fn(*const c_void, *const u8, *const usize);
type DispatchEntry = unsafe extern "C" fn(
   *const u8,
   *const u8,
   usize,
   *const u8,
   usize,
   *const c_void,
   *const c_void,
   usize,
);

const METHODS: usize = 16;
const ALIGNMENT: usize = 2;
const DISPATCH: usize = DISPATCH_SLOT / size_of::<usize>();
const COUNTERS: usize = 2 * size_of::<usize>();

type Table = [usize; METHODS];

#[derive(Default)]
struct Watched {
   tables:    HashMap<usize, &'static Table>,
   observers: HashMap<usize, DispatchEntry>,
}

static REGISTER: Original<RegisterCall> = Original::new();
static MAPPED: OnceLock<Vec<std::ops::Range<usize>>> = OnceLock::new();
static WATCHED: LazyLock<RwLock<Watched>> = LazyLock::new(RwLock::default);
static STRANGER: Flag = Flag::off();

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
   let Some(found) = located::get("gateway::dispatch_observers", || {
      gateway::dispatch_watch(ix)
   })
   .or_warn("dispatch observers", "") else {
      return;
   };
   MAPPED.get_or_init(|| {
      let ends = |start: usize, len: usize| start..start + len;
      image
         .segments
         .iter()
         .map(|part| ends(part.addr, part.bytes.len()))
         .collect()
   });
   if unsafe { REGISTER.at_entry(image, found.register, register, "dispatch observers") } {
      log::info!(
         "dispatch observers: watching registrations at {:#x}",
         found.register
      );
   }
}

unsafe extern "C" fn register(client: *const c_void, observer: *const u8, methods: *const usize) {
   let own = panic::catch_unwind(AssertUnwindSafe(|| {
      let table = unsafe { load_table(methods) }?;
      Some(watch(observer as usize, methods as usize, table))
   }))
   .unwrap_or_else(|_| {
      log::error!("dispatch observers: could not follow a registration");
      None
   });
   unsafe { REGISTER.function()(client, observer, own.map_or(methods, |own| own.as_ptr())) }
}

unsafe fn load_table(methods: *const usize) -> Option<Table> {
   let start = methods as usize;
   let part = MAPPED.get()?.iter().find(|part| part.contains(&start))?;
   let readable = ((part.end - start) / size_of::<usize>()).min(METHODS);
   if readable <= DISPATCH {
      return None;
   }
   let mut table = [0; METHODS];
   table[..readable].copy_from_slice(unsafe { slice::from_raw_parts(methods, readable) });
   Some(table)
}

fn watch(observer: usize, from: usize, mut table: Table) -> &'static Table {
   let value = observer + COUNTERS.next_multiple_of(table[ALIGNMENT].max(1));
   let dispatch = function_at(table[DISPATCH]);
   let mut watched = WATCHED.write().unwrap_or_else(PoisonError::into_inner);
   watched.observers.insert(value, dispatch);
   watched.tables.entry(from).or_insert_with(|| {
      table[DISPATCH] = address_of(dispatched as DispatchEntry);
      Box::leak(Box::new(table))
   })
}

fn dispatch_of(observer: *const u8) -> Option<DispatchEntry> {
   let watched = WATCHED.read().unwrap_or_else(PoisonError::into_inner);
   watched.observers.get(&(observer as usize)).copied()
}

unsafe extern "C" fn dispatched(
   observer: *const u8,
   name: *const u8,
   name_span: usize,
   json: *const u8,
   json_len: usize,
   store: *const c_void,
   effects: *const c_void,
   effects_len: usize,
) {
   let Some(dispatch) = dispatch_of(observer) else {
      if STRANGER.turn(true) {
         log::error!(
            "dispatch observers: {observer:p} was never registered, its events are skipped"
         );
      }
      return;
   };
   let wanted = panic::catch_unwind(|| {
      let name = (!name.is_null()).then(|| unsafe { slice::from_raw_parts(name, name_span) });
      name.map_or(EventVerdict::Pass, |name| event_verdict(name, json))
   });
   let own = match wanted {
      Ok(EventVerdict::Drop) => return,
      Ok(EventVerdict::Replace(own)) => Some(own),
      Ok(EventVerdict::Pass) | Err(_) => None,
   };
   let (json, json_len) = own
      .as_ref()
      .map_or((json, json_len), |own| (own.as_ptr(), own.len()));
   unsafe {
      dispatch(
         observer,
         name,
         name_span,
         json,
         json_len,
         store,
         effects,
         effects_len,
      )
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   unsafe extern "C" fn nothing(
      _: *const u8,
      _: *const u8,
      _: usize,
      _: *const u8,
      _: usize,
      _: *const c_void,
      _: *const c_void,
      _: usize,
   ) {
   }

   fn table(alignment: usize) -> Table {
      let mut table = [1; METHODS];
      table[ALIGNMENT] = alignment;
      table[DISPATCH] = address_of(nothing as DispatchEntry);
      table
   }

   #[test]
   fn a_registered_observer_is_found_behind_its_counters() {
      for (alignment, behind, at) in [
         (1, 16, 0x1000),
         (8, 16, 0x2000),
         (16, 16, 0x3000),
         (32, 32, 0x4000),
         (64, 64, 0x5000),
      ] {
         watch(at, 0x90, table(alignment));
         let found = dispatch_of((at + behind) as *const u8).map(address_of);
         assert_eq!(
            found,
            Some(address_of(nothing as DispatchEntry)),
            "alignment {alignment}"
         );
      }
   }

   #[test]
   fn only_the_dispatch_method_is_swapped_and_each_table_is_copied_once() {
      let first = watch(0x6000, 0x91, table(8));
      let second = watch(0x7000, 0x91, table(8));
      assert!(std::ptr::eq(first, second));
      let expected = table(8);
      for (at, (own, before)) in first.iter().zip(expected).enumerate() {
         let wanted = if at == DISPATCH {
            address_of(dispatched as DispatchEntry)
         } else {
            before
         };
         assert_eq!(*own, wanted, "method {at}");
      }
   }
}
