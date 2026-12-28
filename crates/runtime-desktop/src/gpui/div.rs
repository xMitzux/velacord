use std::ffi::c_void;
#[cfg(x86_desktop)] use std::{
   ptr,
   sync::OnceLock,
};

use super::{
   raw::{
      Handler,
      RawAnyElement,
      RawButton,
      RawDiv,
      RcFnVtbl,
      gpui_px,
   },
   style::{
      ALIGN_CENTER,
      JUSTIFY_BETWEEN,
      POINTING_HAND,
      Style,
   },
   toolkit::{
      BtnSize,
      BtnVariant,
      Toolkit,
      toolkit,
   },
};

impl RawDiv {
   pub fn with(self, child: Self) -> Self {
      match toolkit() {
         Some(kit) => kit.with_div(self, child),
         None => self,
      }
   }

   pub fn with_all(self, children: impl IntoIterator<Item = Self>) -> Self {
      children.into_iter().fold(self, Self::with)
   }

   pub fn with_button(self, button: RawButton) -> Self {
      match toolkit() {
         Some(kit) => kit.with_button(self, button),
         None => self,
      }
   }

   pub fn holding(mut self, mut element: RawAnyElement) -> Option<Self> {
      push_any(&mut self, &mut element).then_some(self)
   }

   pub fn styled(mut self, look: impl FnOnce(&Style)) -> Self {
      style_div(&mut self, look);
      self
   }

   pub fn into_element(self) -> Option<RawAnyElement> {
      toolkit().map(|kit| kit.element(self))
   }
}

impl Toolkit {
   pub fn stacked(&self, gap: u64) -> RawDiv {
      let stack = self.flex_down(self.div());
      stack.styled(|s| s.lengths(&s.at.flex.gap, gap))
   }

   pub fn lined_up(&self, gap: u64, spread: bool) -> RawDiv {
      self.flex(self.div()).styled(|s| {
         s.lengths(&s.at.flex.gap, gap);
         s.set(s.at.flex.align, ALIGN_CENTER);
         if spread {
            s.set(s.at.flex.justify, JUSTIFY_BETWEEN);
         }
      })
   }
}

pub fn raw_div() -> Option<RawDiv> {
   toolkit().map(Toolkit::div)
}

pub fn flex(div: RawDiv) -> Option<RawDiv> {
   toolkit().map(|kit| kit.flex(div))
}

pub fn v_stack(gap: f32) -> Option<RawDiv> {
   toolkit().map(|kit| kit.stacked(gpui_px(gap)))
}

pub fn h_row(gap: f32, spread: bool) -> Option<RawDiv> {
   toolkit().map(|kit| kit.lined_up(gpui_px(gap), spread))
}

pub fn push_div(parent: RawDiv, child: RawDiv) -> RawDiv {
   parent.with(child)
}

pub fn push_raw_button(parent: RawDiv, button: RawButton) -> RawDiv {
   parent.with_button(button)
}

pub fn push_any(parent: &mut RawDiv, child: &mut RawAnyElement) -> bool {
   toolkit().is_some_and(|kit| unsafe { kit.push(parent, child) })
}

pub fn push_child(list: *mut c_void, child: &mut RawAnyElement) -> bool {
   toolkit().is_some_and(|kit| unsafe { kit.push_into(list, child) })
}

pub fn str_to_any(text: &str) -> Option<RawAnyElement> {
   toolkit()?.text(text)
}

pub fn text_block(title: &str, text: &str) -> Option<RawDiv> {
   toolkit().map(|kit| kit.text_block(title, text))
}

pub fn write_any(div: RawDiv, out: *mut RawAnyElement) {
   if let Some(kit) = toolkit() {
      unsafe { kit.finish(div, out) };
   }
}

pub fn div_any(div: RawDiv) -> Option<RawAnyElement> {
   div.into_element()
}

pub fn build_raw_button(
   id: &str,
   label: &str,
   variant: BtnVariant,
   size: BtnSize,
   on_click: *const RcFnVtbl,
   value: u64,
) -> Option<RawButton> {
   let kit = toolkit()?;
   let on_click = Handler::new(kit, on_click, value);
   Some(kit.button(id, label, (variant, size), on_click))
}

pub fn style_div(div: &mut RawDiv, look: impl FnOnce(&Style)) {
   let style = toolkit().and_then(|kit| unsafe { kit.style(div) });
   if let Some(style) = style {
      look(&style);
   }
}

#[cfg(all(windows, x86_desktop))]
pub unsafe fn style_at(div: *mut RawDiv, look: impl FnOnce(&Style)) {
   let style = toolkit().and_then(|kit| unsafe { kit.style(div) });
   if let Some(style) = style {
      look(&style);
   }
}

pub fn pointing(div: &mut RawDiv) {
   style_div(div, |s| s.set(s.at.cursor, POINTING_HAND));
}

#[cfg(not(x86_desktop))]
pub const fn hover_background(_div: &mut RawDiv, _id: &str, _color: [f32; 4]) {}

#[cfg(not(x86_desktop))]
pub const fn supports_hover_style() -> bool {
   false
}

#[cfg(x86_desktop)]
pub fn hover_background(div: &mut RawDiv, id: &str, color: [f32; 4]) {
   hover_style(div, id, |s| s.solid_background(color));
}

#[cfg(x86_desktop)]
pub fn supports_hover_style() -> bool {
   let fresh = toolkit().and_then(FreshStyle::of);
   fresh.is_some() && crate::modal::supports_div_id()
}

#[cfg(x86_desktop)]
#[derive(Clone, Copy)]
enum FreshStyle {
   Made(unsafe extern "C" fn(*mut u8) -> *mut u8),
   Copied(&'static [u8]),
}

#[cfg(x86_desktop)]
impl FreshStyle {
   fn of(kit: &'static Toolkit) -> Option<Self> {
      let made = |make| Self::Made(crate::detour::function_at(make));
      let copied = || Self::untouched(kit).map(Self::Copied);
      kit.hover?.init.map(made).or_else(copied)
   }

   fn untouched(kit: &'static Toolkit) -> Option<&'static [u8]> {
      static UNTOUCHED: OnceLock<Option<Box<[u8]>>> = OnceLock::new();
      let read = || {
         let mut div = kit.div();
         let style = unsafe { kit.style(&raw mut div) }?;
         let bytes = unsafe { std::slice::from_raw_parts(style.start(), style.at.bytes) };
         Some(bytes.into())
      };
      UNTOUCHED.get_or_init(read).as_deref()
   }

   unsafe fn write(self, place: *mut u8) {
      match self {
         Self::Made(make) => {
            unsafe { make(place) };
         },
         Self::Copied(bytes) => unsafe {
            ptr::copy_nonoverlapping(bytes.as_ptr(), place, bytes.len());
         },
      }
   }
}

#[cfg(x86_desktop)]
#[expect(clippy::cast_ptr_alignment, reason = "the slot holds a word")]
pub fn hover_style(div: &mut RawDiv, id: &str, look: impl FnOnce(&Style)) -> bool {
   const ALIGN: usize = 8;
   let Some(kit) = toolkit() else {
      return false;
   };
   let (Some(hover), Some(fresh)) = (kit.hover, FreshStyle::of(kit)) else {
      return false;
   };
   if !crate::modal::set_div_id(div, id) {
      return false;
   }
   let interactivity = div.pointer(kit.layout.div.interactivity.at);
   if interactivity.is_null() {
      return false;
   }
   let slot = interactivity.wrapping_add(hover.at).cast::<*mut u8>();
   if !unsafe { slot.read_unaligned() }.is_null() {
      return false;
   }
   let place = kit.alloc(kit.layout.style.bytes, ALIGN);
   unsafe { fresh.write(place) };
   if let Some(style) = Style::over(place) {
      look(&style);
   }
   unsafe { slot.write_unaligned(place) };
   true
}
