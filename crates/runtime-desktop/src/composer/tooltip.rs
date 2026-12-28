use std::{
   mem::MaybeUninit,
   ptr,
   sync::OnceLock,
};

use phoenix_sigs::{
   Found,
   locate::{
      clickable::{
         Clickable,
         clickable,
      },
      parts::Element,
   },
};

use crate::{
   detour::{
      function_at,
      sret_wrap,
   },
   gpui::{
      self,
      RawAnyElement,
      RawDiv,
      Scratch,
      SharedString,
      intern_str,
      push_any,
      write_any,
   },
   located::{
      self,
      LazyIndex,
   },
};

type NewFn = unsafe extern "C" fn(*mut u8, *const u8, usize, *mut SharedString) -> *mut u8;
type IntoAnyFn = unsafe extern "C" fn(*mut RawAnyElement, *mut u8) -> *mut RawAnyElement;

const ROOM: usize = 0x400;
const ABOVE: u8 = 0;
const UNSET: u8 = 0xFF;

static CLICKABLE: OnceLock<Clickable> = OnceLock::new();

pub fn install(ix: &LazyIndex<'_>) {
   let found = located::get("clickable::clickable", || clickable(ix));
   match found.and_then(usable) {
      Ok(found) => {
         CLICKABLE.get_or_init(|| found);
      },
      Err(err) => log::warn!("composer buttons: {err}, buttons have no tooltips"),
   }
}

fn usable(found: Clickable) -> Found<Clickable> {
   let div = gpui::layout().map(|layout| layout.div.bytes);
   if !fits(&found, div) {
      return Err(format!(
         "Clickable is {:#x} bytes with a {:#x}-byte Div and the tooltip at +{:#x}, not {div:x?}",
         found.element.bytes, found.inner.bytes, found.tooltip
      ));
   }
   let callable = |func: usize| sret_wrap(func).map_err(|err| format!("{err} to {func:#x}"));
   let element = Element {
      make: callable(found.element.make)?,
      finish: callable(found.element.finish)?,
      ..found.element
   };
   Ok(Clickable { element, ..found })
}

fn fits(found: &Clickable, div: Option<usize>) -> bool {
   let inner = found.inner.at..found.inner.at + found.inner.bytes;
   found.element.bytes <= ROOM
      && inner.end <= found.element.bytes
      && div == Some(found.inner.bytes)
      && found.tooltip < found.element.bytes
      && !inner.contains(&found.tooltip)
}

pub fn wrap(cell: RawDiv, id: &str, tip: &str) -> Result<RawAnyElement, RawDiv> {
   let Some(found) = CLICKABLE.get() else {
      return Err(cell);
   };
   let id = intern_str(id);
   let new = function_at::<NewFn>(found.element.make);
   let into_any = function_at::<IntoAnyFn>(found.element.finish);
   let mut tip = SharedString::from_str(tip);
   let mut clickable = Scratch::<ROOM>::zeroed();
   let mut content = MaybeUninit::<RawAnyElement>::uninit();
   let mut wrapped = MaybeUninit::<RawAnyElement>::uninit();
   write_any(cell, content.as_mut_ptr());
   unsafe {
      new(clickable.as_mut_ptr(), id.as_ptr(), id.len(), &raw mut tip);
      let place = clickable.as_mut_ptr().add(found.inner.at);
      let mut inner = RawDiv::zeroed();
      ptr::copy_nonoverlapping(place, inner.as_mut_ptr(), found.inner.bytes);
      push_any(&mut inner, &mut content.assume_init());
      ptr::copy_nonoverlapping(inner.as_ptr(), place, found.inner.bytes);
      if clickable.bytes()[found.tooltip] == UNSET {
         clickable.put(found.tooltip, ABOVE);
      }
      into_any(wrapped.as_mut_ptr(), clickable.as_mut_ptr());
      Ok(wrapped.assume_init())
   }
}

#[cfg(test)]
mod tests {
   use phoenix_sigs::locate::parts::Boxed;

   use super::*;

   #[test]
   fn the_tooltip_lies_in_the_element_but_not_in_its_div() {
      let found = Clickable {
         element: Element {
            make:   0,
            finish: 0,
            bytes:  0x300,
         },
         inner:   Boxed {
            at:    0x10,
            bytes: 0x200,
         },
         tooltip: 0x2F0,
      };
      assert!(fits(&found, Some(0x200)));
      assert!(!fits(&found, None));
      assert!(!fits(&found, Some(0x208)));
      for wrong in [
         Clickable {
            element: Element {
               bytes: ROOM + 1,
               ..found.element
            },
            ..found
         },
         Clickable {
            inner: Boxed {
               at: 0x108,
               ..found.inner
            },
            ..found
         },
         Clickable {
            tooltip: 0x300,
            ..found
         },
         Clickable {
            tooltip: 0x20F,
            ..found
         },
         Clickable {
            tooltip: 0x10,
            ..found
         },
      ] {
         assert!(!fits(&wrong, Some(0x200)), "{wrong:x?}");
      }
   }
}
