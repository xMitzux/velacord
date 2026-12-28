#[cfg(any(x86_desktop, target_os = "macos"))]
use std::ffi::c_void;
use std::{
   mem::MaybeUninit,
   sync::{
      Mutex,
      OnceLock,
   },
};

use phoenix_sigs::locate::selectable::{
   Handle,
   Selectable,
};

#[cfg(any(x86_desktop, target_os = "macos"))]
use crate::modal;
use crate::{
   detour::function_at,
   edge_scroll,
   gpui::{
      self,
      RawAnyElement,
      RawDiv,
      SharedString,
   },
   host::{
      Parts,
      WORD,
   },
   located::{
      self,
      LazyIndex,
   },
   switches::locked,
};

type Selection = [usize; 3];
type IntoAny = unsafe extern "C" fn(*mut RawAnyElement, *mut u8) -> *mut RawAnyElement;

static FOUND: OnceLock<Selectable> = OnceLock::new();
static COPY: OnceLock<usize> = OnceLock::new();
static OPEN: Mutex<Option<(u64, Selection)>> = Mutex::new(None);

#[repr(C, align(8))]
struct Room([u8; Self::BYTES]);

impl Room {
   const BYTES: usize = 0x100;

   const fn empty() -> Self {
      Self([0; Self::BYTES])
   }

   const fn holds(found: &Selectable) -> bool {
      found.text.places.bytes <= Self::BYTES
         && found.scope.bytes <= Self::BYTES
         && found.region.bytes <= Self::BYTES
   }

   const fn start(&mut self) -> *mut u8 {
      self.0.as_mut_ptr()
   }

   fn put<T>(&mut self, at: usize, value: T) {
      let field = &mut self.0[at..at + size_of::<T>()];
      unsafe { field.as_mut_ptr().cast::<T>().write_unaligned(value) };
   }
}

pub fn install(ix: &LazyIndex<'_>) {
   match located::SELECTABLE.get(ix) {
      Ok(found) if Room::holds(&found) => {
         log::info!("selectable text: text_into_any @ {:#x}", found.text.finish);
         FOUND.get_or_init(|| found);
      },
      Ok(_) => log::warn!("selectable text: a value outgrew its room, page text stays plain"),
      Err(err) => log::warn!("selectable text: {err}, page text stays plain"),
   }
   match located::SELECTION_COPY.get(ix) {
      Ok(copy) => {
         COPY.get_or_init(|| copy);
      },
      Err(err) => log::warn!("selectable text: {err}, Ctrl+C copies nothing"),
   }
}

pub fn ready() -> bool {
   FOUND.get().is_some() && gpui::supports_push_any()
}

#[cfg(any(x86_desktop, target_os = "macos"))]
pub unsafe fn copy(app: *mut c_void) -> bool {
   type Copy = unsafe extern "C" fn(*const usize, *mut c_void) -> bool;

   let Some(&copy) = COPY.get().filter(|_| modal::is_open()) else {
      return false;
   };
   let open = *locked(&OPEN);
   open.is_some_and(|(_, selection)| unsafe { function_at::<Copy>(copy)(selection.as_ptr(), app) })
}

pub fn text(text: &str, key: u64) -> Option<RawAnyElement> {
   type IntoAny = unsafe extern "C" fn(*mut RawAnyElement, *mut u8, usize) -> *mut RawAnyElement;

   let found = FOUND.get()?;
   let mut room = Room::empty();
   let at = found.text.places;
   room.put(at.keyed, 1_u64);
   room.put(at.key, key);
   room.put(at.highlights, Parts::empty(WORD));
   room.put(at.text, SharedString::from_str(text));
   room.put(at.caller, found.caller);
   let into_any: IntoAny = function_at(found.text.finish);
   let mut any = MaybeUninit::uninit();
   unsafe {
      into_any(any.as_mut_ptr(), room.start(), found.caller);
      Some(any.assume_init())
   }
}

fn new_selection(found: &Selectable) -> Selection {
   type Pair = unsafe extern "Rust" fn() -> (usize, usize);
   type Triple = unsafe extern "C" fn(*mut Selection) -> *mut Selection;

   match found.handle.shape {
      Handle::Pair => {
         let (chosen, state) = unsafe { function_at::<Pair>(found.handle.make)() };
         [chosen, state, 0]
      },
      Handle::Triple => {
         let mut selection = [0; 3];
         unsafe { function_at::<Triple>(found.handle.make)(&raw mut selection) };
         selection
      },
   }
}

fn selection_on(page: u64, new: impl FnOnce() -> Selection) -> Selection {
   let mut open = locked(&OPEN);
   if let Some((_, selection)) = open.filter(|&(on, _)| on == page) {
      return selection;
   }
   let selection = new();
   *open = Some((page, selection));
   selection
}

pub fn region(child: RawAnyElement, page: u64, key: u64) -> RawAnyElement {
   type Wrap = unsafe extern "C" fn(*mut u8, *const Selection, *mut u8) -> *mut u8;

   let Some(found) = FOUND.get() else {
      return child;
   };
   let selection = selection_on(page, || new_selection(found));
   let mut scope = Room::empty();
   scope.put(found.scope.child, child);
   scope.put(found.scope.key, key);
   if let Some(tag) = found.scope.tag {
      scope.put(tag.at, tag.value);
   }
   for (at, &shared) in selection[..found.handle.shape.words()].iter().enumerate() {
      scope.put(found.scope.handle + at * WORD, shared);
      unsafe { *std::ptr::with_exposed_provenance_mut::<usize>(shared) += 1 };
   }
   let wrap: Wrap = function_at(found.region.make);
   let into_any: IntoAny = function_at(found.region.finish);
   let mut region = Room::empty();
   let mut any = MaybeUninit::uninit();
   unsafe {
      wrap(region.start(), &raw const selection, scope.start());
      into_any(any.as_mut_ptr(), region.start());
      any.assume_init()
   }
}

pub fn code_box(mut code: RawDiv, id: &str, page: u64, key: u64) -> RawAnyElement {
   edge_scroll::attach(&mut code, id, page);
   let mut any = MaybeUninit::uninit();
   gpui::write_any(code, any.as_mut_ptr());
   region(unsafe { any.assume_init() }, page, key)
}

#[cfg(test)]
mod tests {
   use phoenix_sigs::locate::{
      parts::Element,
      selectable::{
         ScopeLayout,
         SelectableText,
         SelectionHandle,
         TextLayout,
      },
   };

   use super::*;

   #[test]
   fn a_page_keeps_its_selection_until_another_opens() {
      assert_eq!(selection_on(1, || [1, 2, 3]), [1, 2, 3]);
      assert_eq!(selection_on(1, || [4, 5, 6]), [1, 2, 3]);
      assert_eq!(selection_on(2, || [4, 5, 6]), [4, 5, 6]);
      assert_eq!(selection_on(1, || [7, 8, 9]), [7, 8, 9]);
   }

   #[test]
   fn a_value_that_outgrew_its_room_is_not_used() {
      let found = |[text, scope, region]: [usize; 3]| {
         Selectable {
            text:   SelectableText {
               finish: 0,
               places: TextLayout {
                  bytes:      text,
                  keyed:      0,
                  key:        0,
                  highlights: 0,
                  text:       0,
                  caller:     0,
               },
            },
            handle: SelectionHandle {
               make:  0,
               shape: Handle::Pair,
            },
            scope:  ScopeLayout {
               bytes:  scope,
               child:  0,
               handle: 0,
               key:    0,
               tag:    None,
            },
            region: Element {
               make:   0,
               finish: 0,
               bytes:  region,
            },
            caller: 0,
         }
      };
      assert!(Room::holds(&found([Room::BYTES; 3])));
      for large in 0..3 {
         let mut sizes = [8; 3];
         sizes[large] = Room::BYTES + 1;
         assert!(!Room::holds(&found(sizes)), "{sizes:?}");
      }
   }

   #[test]
   fn a_value_lands_where_it_belongs() {
      let mut room = Room::empty();
      room.put(4, 0x0102_0304_0506_0708_u64);
      assert_eq!(room.0[4..12], 0x0102_0304_0506_0708_u64.to_ne_bytes());
      assert!(
         room.0[..4]
            .iter()
            .chain(&room.0[12..])
            .all(|&byte| byte == 0)
      );
   }
}
