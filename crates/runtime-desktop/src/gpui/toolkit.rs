use std::{
   ffi::c_void,
   fmt,
   ptr,
   sync::OnceLock,
};

#[cfg(x86_desktop)]
use phoenix_sigs::locate::gpui::{
   DressHover,
   dress_hover,
};
use phoenix_sigs::{
   Found,
   layout,
   locate::{
      gpui::Gpui,
      gpui_layout::GpuiLayout,
   },
};

use super::{
   raw::{
      BareBox,
      BareButton,
      Handler,
      RawElement,
      RcParts,
      Scratch,
      TextRef,
      intern_str,
   },
   style::Style,
};
use crate::{
   detour::function_at,
   located::{
      GPUI,
      GPUI_LAYOUTS,
      LazyMap,
      OrWarn as _,
   },
   with_result_place,
};

pub type Make1<T, A> = unsafe extern "C" fn(*mut T, A) -> *mut T;
pub type Make2<T, A, B> = unsafe extern "C" fn(*mut T, A, B) -> *mut T;
pub type Make3<T, A, B, C> = unsafe extern "C" fn(*mut T, A, B, C) -> *mut T;
type StyleCall = unsafe extern "C" fn(*mut BareBox) -> *mut u8;
type PushCall = unsafe extern "C" fn(*mut c_void, *mut RawElement);
type AllocCall = unsafe extern "C" fn(align: usize, bytes: usize) -> *mut u8;

type BareSwitch = Scratch<{ layout::SCRATCH_BYTES }>;

#[derive(Clone, Copy)]
#[repr(u8)]
pub enum ButtonKind {
   Primary   = 0,
   Secondary = 1,
   Critical  = 3,
}

#[derive(Clone, Copy)]
#[repr(u8)]
pub enum ButtonHeight {
   Small  = 1,
   Medium = 2,
}

pub struct Toolkit {
   pub layout: GpuiLayout,
   builders:   Gpui,
   #[cfg(x86_desktop)]
   pub hover:  Option<DressHover>,
}

static TOOLKIT: OnceLock<Toolkit> = OnceLock::new();

pub fn toolkit() -> Option<&'static Toolkit> {
   TOOLKIT.get()
}

pub fn located() -> bool {
   toolkit().is_some()
}

pub fn locate(ix: &LazyMap<'_>) -> bool {
   if located() {
      return true;
   }
   let without = "the settings page and additions stay off";
   let Some(found) = Toolkit::find(ix).or_warn("desktop gpui", without) else {
      return false;
   };
   let Toolkit {
      builders, layout, ..
   } = TOOLKIT.get_or_init(|| found);
   log::info!("interface: Mana's own builders at {builders:x?}");
   log::info!("the layout of gpui: {layout:x?}");
   true
}

pub fn callable<'a>(builders: impl IntoIterator<Item = &'a mut usize>) -> Result<(), &'static str> {
   for builder in builders {
      *builder = with_result_place(*builder)?;
   }
   Ok(())
}

pub struct Widget<T: 'static> {
   pub name:     &'static str,
   pub without:  &'static str,
   pub size:     fn(&T) -> usize,
   pub builders: fn(&mut T) -> Vec<&mut usize>,
}

impl<T: Copy + fmt::Debug> Widget<T> {
   const ROOM: usize = layout::SCRATCH_BYTES;

   pub fn keep(&self, slot: &OnceLock<T>, found: Found<Option<T>>) {
      let Self { name, without, .. } = self;
      let mut found = match found {
         Ok(Some(found)) => found,
         Ok(None) => return log::info!("interface: {name} can't be built here"),
         Err(err) => return log::warn!("trouble with the layout of gpui: {err}, {without}"),
      };
      let size = (self.size)(&found);
      if size > Self::ROOM {
         return log::warn!(
            "interface: {name} takes {size:#x} bytes, more than {:#x}, {without}",
            Self::ROOM
         );
      }
      log::info!("interface: builders of {name}: {found:x?}");
      match callable((self.builders)(&mut found)) {
         Ok(()) => {
            slot.get_or_init(|| found);
         },
         Err(err) => log::warn!("trouble with the layout of gpui: {err}, {without}"),
      }
   }
}

impl Toolkit {
   fn find(ix: &LazyMap<'_>) -> Found<Self> {
      let mut builders = GPUI.get(ix)?;
      let layout = GPUI_LAYOUTS.get(ix)?;
      callable([
         &mut builders.div.make,
         &mut builders.div.flex,
         &mut builders.div.down,
         &mut builders.div.on_box,
         &mut builders.div.with_button,
         &mut builders.div.finish,
         &mut builders.text.block,
         &mut builders.switch.make,
         &mut builders.switch.finish,
         &mut builders.button.make,
         &mut builders.row,
      ])?;
      callable(&mut builders.text.finish)?;
      Ok(Self {
         #[cfg(x86_desktop)]
         hover: crate::located::get("gpui::dress_hover", || dress_hover(ix, &builders, &layout))
            .or_warn("desktop gpui", "nothing lights up under the mouse"),
         layout,
         builders,
      })
   }

   pub const fn caller(&self) -> *const c_void {
      ptr::with_exposed_provenance(self.builders.caller)
   }

   pub const fn holds_elements(&self) -> bool {
      self.builders.div.push.is_some()
   }

   pub const fn draws_text(&self) -> bool {
      self.holds_elements() && self.builders.text.finish.is_some()
   }

   pub fn alloc(&self, bytes: usize, align: usize) -> *mut u8 {
      let alloc: AllocCall = function_at(self.builders.alloc);
      unsafe { alloc(align, bytes) }
   }

   #[expect(clippy::cast_ptr_alignment, reason = "the block is made for its type")]
   pub fn shared(&self, value: u64) -> *mut RcParts {
      let place = self.alloc(size_of::<RcParts>(), align_of::<RcParts>());
      let place = place.cast::<RcParts>();
      unsafe { place.write_unaligned(RcParts::counted(1, value)) };
      place
   }

   pub fn div(&self) -> BareBox {
      let new: Make1<BareBox, *const c_void> = function_at(self.builders.div.make);
      BareBox::built(|out| unsafe { new(out, self.caller()) })
   }

   fn turned(step: usize, mut div: BareBox) -> BareBox {
      let turn: Make1<BareBox, *mut BareBox> = function_at(step);
      BareBox::built(|out| unsafe { turn(out, &raw mut div) })
   }

   pub fn flex(&self, div: BareBox) -> BareBox {
      Self::turned(self.builders.div.flex, div)
   }

   pub fn flex_down(&self, div: BareBox) -> BareBox {
      Self::turned(self.builders.div.down, self.flex(div))
   }

   pub unsafe fn style(&self, div: *mut BareBox) -> Option<Style> {
      let style: StyleCall = function_at(self.builders.div.style);
      Style::over(unsafe { style(div) })
   }

   pub fn on_box(&self, mut parent: BareBox, mut child: BareBox) -> BareBox {
      let join: Make2<BareBox, *mut BareBox, *mut BareBox> = function_at(self.builders.div.on_box);
      BareBox::built(|out| unsafe { join(out, &raw mut parent, &raw mut child) })
   }

   pub fn with_button(&self, mut parent: BareBox, mut button: BareButton) -> BareBox {
      let join: Make2<BareBox, *mut BareBox, *mut BareButton> =
         function_at(self.builders.div.with_button);
      BareBox::built(|out| unsafe { join(out, &raw mut parent, &raw mut button) })
   }

   pub unsafe fn push_into(&self, list: *mut c_void, element: &mut RawElement) -> bool {
      let Some(push) = self.builders.div.push else {
         return false;
      };
      unsafe { function_at::<PushCall>(push)(list, element) };
      true
   }

   pub unsafe fn push(&self, div: *mut BareBox, element: &mut RawElement) -> bool {
      unsafe {
         let list = div.cast::<u8>().add(self.layout.div.children);
         self.push_into(list.cast(), element)
      }
   }

   pub unsafe fn finish(&self, mut div: BareBox, out: *mut RawElement) {
      let finish: Make1<RawElement, *mut BareBox> = function_at(self.builders.div.finish);
      unsafe { finish(out, &raw mut div) };
   }

   pub fn element(&self, div: BareBox) -> RawElement {
      RawElement::built(|out| {
         unsafe { self.finish(div, out) };
         out
      })
   }

   pub fn text(&self, text: &str) -> Option<RawElement> {
      let finish: Make1<RawElement, *mut TextRef> = function_at(self.builders.text.finish?);
      let mut text = TextRef::from_str(text);
      Some(RawElement::built(|out| unsafe {
         finish(out, &raw mut text)
      }))
   }

   pub fn block_of_text(&self, title: &str, text: &str) -> BareBox {
      let new: Make2<BareBox, *const TextRef, *const TextRef> =
         function_at(self.builders.text.block);
      let [title, text] = [title, text].map(TextRef::from_str);
      BareBox::built(|out| unsafe { new(out, &raw const title, &raw const text) })
   }

   pub fn button(
      &self,
      id: &str,
      label: &str,
      look: (ButtonKind, ButtonHeight),
      called_on_click: Handler,
   ) -> BareButton {
      let new: Make3<BareButton, *const u8, usize, *const TextRef> =
         function_at(self.builders.button.make);
      let at = &self.layout.button;
      let id = intern_str(id);
      let label = TextRef::from_str(label);
      let mut button =
         BareButton::built(|out| unsafe { new(out, id.as_ptr(), id.len(), &raw const label) });
      button.put(at.look, look.0 as u8);
      button.put(at.scale, look.1 as u8);
      button.put(at.clicked, called_on_click);
      button
   }

   pub fn row_with_action(&self, title: &str, text: &str, mut button: BareButton) -> BareBox {
      let new: Make3<BareBox, *const TextRef, *const TextRef, *mut BareButton> =
         function_at(self.builders.row);
      let [title, text] = [title, text].map(TextRef::from_str);
      BareBox::built(|out| unsafe { new(out, &raw const title, &raw const text, &raw mut button) })
   }

   pub fn switch(
      &self,
      id: &str,
      label: &str,
      about: Option<&str>,
      on: bool,
      on_change: Handler,
   ) -> BareBox {
      let new: Make3<BareSwitch, *const u8, usize, u8> = function_at(self.builders.switch.make);
      let finish: Make1<BareBox, *mut BareSwitch> = function_at(self.builders.switch.finish);
      let at = &self.layout.switch;
      let id = intern_str(id);
      let mut switch =
         BareSwitch::built(|out| unsafe { new(out, id.as_ptr(), id.len(), on.into()) });
      switch.put(at.label, TextRef::from_str(label));
      if let Some(about) = about.filter(|about| !about.is_empty()) {
         switch.put(at.about, TextRef::from_str(about));
      }
      switch.put(at.changed, on_change);
      BareBox::built(|out| unsafe { finish(out, &raw mut switch) })
   }
}

pub fn discords_alloc(size: usize, align: usize) -> Option<*mut u8> {
   toolkit().map(|kit| kit.alloc(size, align))
}

pub fn host_copy(bytes: &[u8]) -> Option<crate::host::Parts> {
   let place = discords_alloc(bytes.len().max(1), 1).filter(|place| !place.is_null())?;
   unsafe { place.copy_from_nonoverlapping(bytes.as_ptr(), bytes.len()) };
   Some(crate::host::Parts {
      cap: bytes.len(),
      ptr: place.expose_provenance(),
      len: bytes.len(),
   })
}

pub fn layout() -> Option<&'static GpuiLayout> {
   toolkit().map(|kit| &kit.layout)
}

pub fn caller_loc() -> Option<*const c_void> {
   toolkit().map(Toolkit::caller)
}

pub fn allocator_address() -> Option<usize> {
   toolkit().map(|kit| kit.builders.alloc)
}

#[must_use]
pub fn can_append_any() -> bool {
   toolkit().is_some_and(Toolkit::holds_elements)
}

#[must_use]
pub fn can_take_extras() -> bool {
   toolkit().is_some_and(Toolkit::draws_text)
}
