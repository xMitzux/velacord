use std::{
   ffi::c_void,
   fmt,
   ptr,
   sync::OnceLock,
};

#[cfg(x86_desktop)]
use phoenix_sigs::locate::gpui::{
   HoverStyle,
   hover_style,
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
      Handler,
      RawAnyElement,
      RawButton,
      RawDiv,
      RcInner,
      Scratch,
      SharedString,
      intern_str,
   },
   style::Style,
};
use crate::{
   detour::function_at,
   located::{
      GPUI,
      GPUI_LAYOUTS,
      LazyIndex,
   },
   sret_wrap,
};

pub type Make1<T, A> = unsafe extern "C" fn(*mut T, A) -> *mut T;
pub type Make2<T, A, B> = unsafe extern "C" fn(*mut T, A, B) -> *mut T;
pub type Make3<T, A, B, C> = unsafe extern "C" fn(*mut T, A, B, C) -> *mut T;
type StyleFn = unsafe extern "C" fn(*mut RawDiv) -> *mut u8;
type PushFn = unsafe extern "C" fn(*mut c_void, *mut RawAnyElement);
type AllocFn = unsafe extern "C" fn(align: usize, bytes: usize) -> *mut u8;

type RawSwitch = Scratch<{ layout::SCRATCH_CAP }>;

#[derive(Clone, Copy)]
#[repr(u8)]
pub enum BtnVariant {
   Primary   = 0,
   Secondary = 1,
   Critical  = 3,
}

#[derive(Clone, Copy)]
#[repr(u8)]
pub enum BtnSize {
   Small  = 1,
   Medium = 2,
}

pub struct Toolkit {
   pub layout: GpuiLayout,
   builders:   Gpui,
   #[cfg(x86_desktop)]
   pub hover:  Option<HoverStyle>,
}

static TOOLKIT: OnceLock<Toolkit> = OnceLock::new();

pub fn toolkit() -> Option<&'static Toolkit> {
   TOOLKIT.get()
}

pub fn located() -> bool {
   toolkit().is_some()
}

pub fn locate(ix: &LazyIndex<'_>) -> bool {
   if located() {
      return true;
   }
   match Toolkit::find(ix) {
      Ok(found) => {
         let Toolkit {
            builders, layout, ..
         } = TOOLKIT.get_or_init(|| found);
         log::info!("desktop gpui: resolved native Mana builders {builders:x?}");
         log::info!("desktop gpui: {layout:x?}");
         true
      },
      Err(err) => {
         log::warn!("desktop gpui: {err}, leaving the settings page and accessories off");
         false
      },
   }
}

pub fn callable<'a>(builders: impl IntoIterator<Item = &'a mut usize>) -> Result<(), &'static str> {
   for builder in builders {
      *builder = sret_wrap(*builder)?;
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
   const ROOM: usize = layout::SCRATCH_CAP;

   pub fn keep(&self, slot: &OnceLock<T>, found: Found<Option<T>>) {
      let Self { name, without, .. } = self;
      let mut found = match found {
         Ok(Some(found)) => found,
         Ok(None) => return log::info!("desktop gpui: this build has no {name} to build"),
         Err(err) => return log::warn!("desktop gpui: {err}, {without}"),
      };
      let size = (self.size)(&found);
      if size > Self::ROOM {
         return log::warn!(
            "desktop gpui: {name} is {size:#x} bytes, over {:#x}, {without}",
            Self::ROOM
         );
      }
      log::info!("desktop gpui: resolved {name} builders {found:x?}");
      match callable((self.builders)(&mut found)) {
         Ok(()) => {
            slot.get_or_init(|| found);
         },
         Err(err) => log::warn!("desktop gpui: {err}, {without}"),
      }
   }
}

impl Toolkit {
   fn find(ix: &LazyIndex<'_>) -> Found<Self> {
      let mut builders = GPUI.get(ix)?;
      let layout = GPUI_LAYOUTS.get(ix)?;
      callable([
         &mut builders.div.make,
         &mut builders.div.flex,
         &mut builders.div.down,
         &mut builders.div.with_div,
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
         hover: Self::hover(ix, &builders, &layout),
         layout,
         builders,
      })
   }

   #[cfg(x86_desktop)]
   fn hover(ix: &LazyIndex<'_>, builders: &Gpui, layout: &GpuiLayout) -> Option<HoverStyle> {
      let found = crate::located::get("gpui::hover_style", || hover_style(ix, builders, layout));
      found
         .inspect_err(|err| log::warn!("desktop gpui: {err}, leaving hover styling off"))
         .ok()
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
      let alloc: AllocFn = function_at(self.builders.alloc);
      unsafe { alloc(align, bytes) }
   }

   #[expect(clippy::cast_ptr_alignment, reason = "the block is made for its type")]
   pub fn shared(&self, value: u64) -> *mut RcInner {
      let place = self.alloc(size_of::<RcInner>(), align_of::<RcInner>());
      let place = place.cast::<RcInner>();
      unsafe { place.write_unaligned(RcInner::counted(1, value)) };
      place
   }

   pub fn div(&self) -> RawDiv {
      let new: Make1<RawDiv, *const c_void> = function_at(self.builders.div.make);
      RawDiv::built(|out| unsafe { new(out, self.caller()) })
   }

   fn turned(step: usize, mut div: RawDiv) -> RawDiv {
      let turn: Make1<RawDiv, *mut RawDiv> = function_at(step);
      RawDiv::built(|out| unsafe { turn(out, &raw mut div) })
   }

   pub fn flex(&self, div: RawDiv) -> RawDiv {
      Self::turned(self.builders.div.flex, div)
   }

   pub fn flex_down(&self, div: RawDiv) -> RawDiv {
      Self::turned(self.builders.div.down, self.flex(div))
   }

   pub unsafe fn style(&self, div: *mut RawDiv) -> Option<Style> {
      let style: StyleFn = function_at(self.builders.div.style);
      Style::over(unsafe { style(div) })
   }

   pub fn with_div(&self, mut parent: RawDiv, mut child: RawDiv) -> RawDiv {
      let join: Make2<RawDiv, *mut RawDiv, *mut RawDiv> = function_at(self.builders.div.with_div);
      RawDiv::built(|out| unsafe { join(out, &raw mut parent, &raw mut child) })
   }

   pub fn with_button(&self, mut parent: RawDiv, mut button: RawButton) -> RawDiv {
      let join: Make2<RawDiv, *mut RawDiv, *mut RawButton> =
         function_at(self.builders.div.with_button);
      RawDiv::built(|out| unsafe { join(out, &raw mut parent, &raw mut button) })
   }

   pub unsafe fn push_into(&self, list: *mut c_void, element: &mut RawAnyElement) -> bool {
      let Some(push) = self.builders.div.push else {
         return false;
      };
      unsafe { function_at::<PushFn>(push)(list, element) };
      true
   }

   pub unsafe fn push(&self, div: *mut RawDiv, element: &mut RawAnyElement) -> bool {
      unsafe {
         let list = div.cast::<u8>().add(self.layout.div.children);
         self.push_into(list.cast(), element)
      }
   }

   pub unsafe fn finish(&self, mut div: RawDiv, out: *mut RawAnyElement) {
      let finish: Make1<RawAnyElement, *mut RawDiv> = function_at(self.builders.div.finish);
      unsafe { finish(out, &raw mut div) };
   }

   pub fn element(&self, div: RawDiv) -> RawAnyElement {
      RawAnyElement::built(|out| {
         unsafe { self.finish(div, out) };
         out
      })
   }

   pub fn text(&self, text: &str) -> Option<RawAnyElement> {
      let finish: Make1<RawAnyElement, *mut SharedString> = function_at(self.builders.text.finish?);
      let mut text = SharedString::from_str(text);
      Some(RawAnyElement::built(|out| unsafe {
         finish(out, &raw mut text)
      }))
   }

   pub fn text_block(&self, title: &str, text: &str) -> RawDiv {
      let new: Make2<RawDiv, *const SharedString, *const SharedString> =
         function_at(self.builders.text.block);
      let [title, text] = [title, text].map(SharedString::from_str);
      RawDiv::built(|out| unsafe { new(out, &raw const title, &raw const text) })
   }

   pub fn button(
      &self,
      id: &str,
      label: &str,
      look: (BtnVariant, BtnSize),
      on_click: Handler,
   ) -> RawButton {
      let new: Make3<RawButton, *const u8, usize, *const SharedString> =
         function_at(self.builders.button.make);
      let at = &self.layout.button;
      let id = intern_str(id);
      let label = SharedString::from_str(label);
      let mut button =
         RawButton::built(|out| unsafe { new(out, id.as_ptr(), id.len(), &raw const label) });
      button.put(at.look, look.0 as u8);
      button.put(at.scale, look.1 as u8);
      button.put(at.clicked, on_click);
      button
   }

   pub fn action_row(&self, title: &str, text: &str, mut button: RawButton) -> RawDiv {
      let new: Make3<RawDiv, *const SharedString, *const SharedString, *mut RawButton> =
         function_at(self.builders.row);
      let [title, text] = [title, text].map(SharedString::from_str);
      RawDiv::built(|out| unsafe { new(out, &raw const title, &raw const text, &raw mut button) })
   }

   pub fn switch(
      &self,
      id: &str,
      label: &str,
      about: Option<&str>,
      on: bool,
      on_change: Handler,
   ) -> RawDiv {
      let new: Make3<RawSwitch, *const u8, usize, u8> = function_at(self.builders.switch.make);
      let finish: Make1<RawDiv, *mut RawSwitch> = function_at(self.builders.switch.finish);
      let at = &self.layout.switch;
      let id = intern_str(id);
      let mut switch =
         RawSwitch::built(|out| unsafe { new(out, id.as_ptr(), id.len(), on.into()) });
      switch.put(at.label, SharedString::from_str(label));
      if let Some(about) = about.filter(|about| !about.is_empty()) {
         switch.put(at.about, SharedString::from_str(about));
      }
      switch.put(at.changed, on_change);
      RawDiv::built(|out| unsafe { finish(out, &raw mut switch) })
   }
}

pub fn host_alloc(size: usize, align: usize) -> Option<*mut u8> {
   toolkit().map(|kit| kit.alloc(size, align))
}

pub fn layout() -> Option<&'static GpuiLayout> {
   toolkit().map(|kit| &kit.layout)
}

pub fn caller_loc() -> Option<*const c_void> {
   toolkit().map(Toolkit::caller)
}

pub fn alloc_or_oom_addr() -> Option<usize> {
   toolkit().map(|kit| kit.builders.alloc)
}

#[must_use]
pub fn supports_push_any() -> bool {
   toolkit().is_some_and(Toolkit::holds_elements)
}

#[must_use]
pub fn supports_accessories() -> bool {
   toolkit().is_some_and(Toolkit::draws_text)
}
