use std::{
   ffi::c_void,
   mem::MaybeUninit,
   sync::{
      Mutex,
      OnceLock,
      PoisonError,
   },
};

use phoenix_sigs::locate::selectable::{
   Handle,
   Selectable,
};

use crate::gpui::{
   self,
   RawAnyElement,
   RawDiv,
   SharedString,
};

type TextIntoAnyFn = unsafe extern "C" fn(*mut RawAnyElement, *mut u8, usize) -> *mut RawAnyElement;
type PairNewFn = unsafe extern "Rust" fn() -> (usize, usize);
type TripleNewFn = unsafe extern "C" fn(*mut [usize; 3]) -> *mut [usize; 3];
type RegionNewFn = unsafe extern "C" fn(*mut u8, *const [usize; 3], *mut u8) -> *mut u8;
type RegionIntoAnyFn = unsafe extern "C" fn(*mut RawAnyElement, *mut u8) -> *mut RawAnyElement;
type CopyFn = unsafe extern "C" fn(*const usize, *mut c_void) -> bool;

const ROOM: usize = 0x100;
type Room = [u64; ROOM / 8];

static FOUND: OnceLock<Selectable> = OnceLock::new();
static COPY: OnceLock<CopyFn> = OnceLock::new();

static HANDLE: Mutex<Option<(u64, [usize; 3])>> = Mutex::new(None);

pub fn install(ix: &crate::located::LazyIndex<'_>) {
   let found = crate::located::SELECTABLE.get(ix);
   match found {
      Ok(found)
         if [found.text.size, found.scope.size, found.region_size]
            .iter()
            .all(|&size| size <= ROOM) =>
      {
         let _ = FOUND.set(found);
         log::info!(
            "selectable text: text_into_any @ {:#x}",
            found.text_into_any
         );
      },
      Ok(_) => log::warn!("selectable text: a value outgrew its room, page text stays plain"),
      Err(err) => log::warn!("selectable text: {err}, page text stays plain"),
   }
   match crate::located::SELECTION_COPY.get(ix) {
      Ok(copy) => {
         let _ = COPY.set(unsafe { std::mem::transmute::<usize, CopyFn>(copy) });
      },
      Err(err) => log::warn!("selectable text: {err}, Ctrl+C copies nothing"),
   }
}

#[cfg(any(x86_desktop, target_os = "macos"))]
pub unsafe fn copy(app: *mut c_void) -> bool {
   let Some(&copy) = COPY.get() else {
      return false;
   };
   if !crate::modal::is_open() {
      return false;
   }
   let Some((_, handle)) = *HANDLE.lock().unwrap_or_else(PoisonError::into_inner) else {
      return false;
   };
   unsafe { copy(&raw const handle[0], app) }
}

pub fn text(text: &str, key: u64) -> Option<RawAnyElement> {
   let found = FOUND.get()?;
   let layout = found.text;
   let mut room: Room = [0; ROOM / 8];
   let base = room.as_mut_ptr().cast::<u8>();
   unsafe {
      base.add(layout.key_tag).cast::<u64>().write_unaligned(1);
      base.add(layout.key).cast::<u64>().write_unaligned(key);
      base
         .add(layout.highlights)
         .cast::<[usize; 3]>()
         .write_unaligned([0, 8, 0]);
      base
         .add(layout.text)
         .cast::<SharedString>()
         .write_unaligned(SharedString::from_str(text));
      base
         .add(layout.caller)
         .cast::<usize>()
         .write_unaligned(found.location);
      let into_any = std::mem::transmute::<usize, TextIntoAnyFn>(found.text_into_any);
      let mut out = MaybeUninit::<RawAnyElement>::uninit();
      into_any(out.as_mut_ptr(), base, found.location);
      Some(out.assume_init())
   }
}

pub fn region(child: RawAnyElement, page: u64, key: u64) -> RawAnyElement {
   let Some(found) = FOUND.get() else {
      return child;
   };
   let mut held = HANDLE.lock().unwrap_or_else(PoisonError::into_inner);
   let handle = match *held {
      Some((open, handle)) if open == page => handle,
      _ => {
         let handle = unsafe {
            match found.handle {
               Handle::Pair => {
                  let (selection, state) =
                     std::mem::transmute::<usize, PairNewFn>(found.handle_new)();
                  [selection, state, 0]
               },
               Handle::Triple => {
                  let mut handle = [0; 3];
                  std::mem::transmute::<usize, TripleNewFn>(found.handle_new)(&raw mut handle);
                  handle
               },
            }
         };
         *held = Some((page, handle));
         handle
      },
   };
   let words = &handle[..found.handle.words()];
   drop(held);
   let mut scope: Room = [0; ROOM / 8];
   let mut region: Room = [0; ROOM / 8];
   let scope_base = scope.as_mut_ptr().cast::<u8>();
   let region_base = region.as_mut_ptr().cast::<u8>();
   unsafe {
      scope_base
         .add(found.scope.child)
         .cast::<RawAnyElement>()
         .write_unaligned(child);
      for (word, &rc) in words.iter().enumerate() {
         scope_base
            .add(found.scope.handle + 8 * word)
            .cast::<usize>()
            .write_unaligned(rc);
      }
      scope_base
         .add(found.scope.key)
         .cast::<u64>()
         .write_unaligned(key);
      if let Some(tag) = found.scope.tag {
         scope_base.add(tag.at).cast::<u64>().write_unaligned(tag.value);
      }
      for &rc in words {
         let strong = std::ptr::with_exposed_provenance_mut::<usize>(rc);
         strong.write(strong.read() + 1);
      }
      std::mem::transmute::<usize, RegionNewFn>(found.region_new)(
         region_base,
         &raw const handle,
         scope_base,
      );
      let mut out = MaybeUninit::<RawAnyElement>::uninit();
      std::mem::transmute::<usize, RegionIntoAnyFn>(found.region_into_any)(
         out.as_mut_ptr(),
         region_base,
      );
      out.assume_init()
   }
}

pub fn ready() -> bool {
   FOUND.get().is_some() && gpui::supports_push_any()
}

pub fn code_box(mut div: RawDiv, id: &str, page: u64, key: u64) -> RawAnyElement {
   crate::edge_scroll::attach(&mut div, id, page);
   let mut any = MaybeUninit::<RawAnyElement>::uninit();
   gpui::write_any(div, any.as_mut_ptr());
   region(unsafe { any.assume_init() }, page, key)
}
