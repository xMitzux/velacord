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
      with_result_place,
   },
   gpui::{
      self,
      BareBox,
      RawElement,
      Scratch,
      TextRef,
      append_any,
      intern_str,
      store_any,
   },
   located::{
      self,
      LazyMap,
   },
};

type NewCall = unsafe extern "C" fn(*mut u8, *const u8, usize, *mut TextRef) -> *mut u8;
type IntoAnyCall = unsafe extern "C" fn(*mut RawElement, *mut u8) -> *mut RawElement;

const ROOM: usize = 0x400;
const ABOVE: u8 = 0;
const UNSET: u8 = 0xFF;

static CLICKABLE: OnceLock<Clickable> = OnceLock::new();

pub fn install(ix: &LazyMap<'_>) {
   let found = located::get("clickable::clickable", || clickable(ix));
   match found.and_then(usable) {
      Ok(found) => {
         CLICKABLE.get_or_init(|| found);
      },
      Err(err) => log::warn!("message box: {err}, buttons show no hint"),
   }
}

fn usable(found: Clickable) -> Found<Clickable> {
   let div = gpui::layout().map(|layout| layout.div.bytes);
   if !fits(&found, div) {
      return Err(format!(
         "expected a Clickable of {:#x} bytes around a Div of {:#x} with its hint at +{:#x}, got \
          {div:x?}",
         found.element.bytes, found.inner.bytes, found.tooltip
      ));
   }
   let callable =
      |func: usize| with_result_place(func).map_err(|err| format!("{err} to {func:#x}"));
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

pub fn wrap(cell: BareBox, id: &str, tip: &str) -> Result<RawElement, BareBox> {
   let Some(found) = CLICKABLE.get() else {
      return Err(cell);
   };
   let id = intern_str(id);
   let new = function_at::<NewCall>(found.element.make);
   let into_any = function_at::<IntoAnyCall>(found.element.finish);
   let mut tip = TextRef::from_str(tip);
   let mut clickable = Scratch::<ROOM>::zeroed();
   let mut content = MaybeUninit::<RawElement>::uninit();
   let mut wrapped = MaybeUninit::<RawElement>::uninit();
   store_any(cell, content.as_mut_ptr());
   unsafe {
      new(clickable.as_mut_ptr(), id.as_ptr(), id.len(), &raw mut tip);
      let place = clickable.as_mut_ptr().add(found.inner.at);
      let mut inner = BareBox::zeroed();
      ptr::copy_nonoverlapping(place, inner.as_mut_ptr(), found.inner.bytes);
      append_any(&mut inner, &mut content.assume_init());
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
