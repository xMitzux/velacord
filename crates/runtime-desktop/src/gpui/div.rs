use std::ffi::c_void;
#[cfg(x86_desktop)] use std::{
   ptr,
   sync::OnceLock,
};

use super::{
   raw::{
      BareBox,
      BareButton,
      ClosureTable,
      Handler,
      RawElement,
      gpui_px,
   },
   style::{
      CENTERED_ITEMS,
      JUSTIFY_BETWEEN,
      POINTING_HAND,
      Style,
   },
   toolkit::{
      ButtonHeight,
      ButtonKind,
      Toolkit,
      toolkit,
   },
};

impl BareBox {
   pub fn with(self, child: Self) -> Self {
      match toolkit() {
         Some(kit) => kit.on_box(self, child),
         None => self,
      }
   }

   pub fn with_all(self, children: impl IntoIterator<Item = Self>) -> Self {
      children.into_iter().fold(self, Self::with)
   }

   pub fn with_button(self, button: BareButton) -> Self {
      match toolkit() {
         Some(kit) => kit.with_button(self, button),
         None => self,
      }
   }

   pub fn holding(mut self, mut element: RawElement) -> Option<Self> {
      append_any(&mut self, &mut element).then_some(self)
   }

   pub fn styled(mut self, look: impl FnOnce(&Style)) -> Self {
      dress_box(&mut self, look);
      self
   }

   pub fn into_element(self) -> Option<RawElement> {
      toolkit().map(|kit| kit.element(self))
   }
}

impl Toolkit {
   pub fn stacked(&self, gap: u64) -> BareBox {
      let stack = self.flex_down(self.div());
      stack.styled(|s| s.lengths(&s.at.flex.gap, gap))
   }

   pub fn lined_up(&self, gap: u64, spread: bool) -> BareBox {
      self.flex(self.div()).styled(|s| {
         s.lengths(&s.at.flex.gap, gap);
         s.set(s.at.flex.align, CENTERED_ITEMS);
         if spread {
            s.set(s.at.flex.justify, JUSTIFY_BETWEEN);
         }
      })
   }
}

pub fn bare_box() -> Option<BareBox> {
   toolkit().map(Toolkit::div)
}

pub fn flex(div: BareBox) -> Option<BareBox> {
   toolkit().map(|kit| kit.flex(div))
}

pub fn pile_up(gap: f32) -> Option<BareBox> {
   toolkit().map(|kit| kit.stacked(gpui_px(gap)))
}

pub fn line_up(gap: f32, spread: bool) -> Option<BareBox> {
   toolkit().map(|kit| kit.lined_up(gpui_px(gap), spread))
}

pub fn append_box(parent: BareBox, child: BareBox) -> BareBox {
   parent.with(child)
}

pub fn append_bare_button(parent: BareBox, button: BareButton) -> BareBox {
   parent.with_button(button)
}

pub fn append_any(parent: &mut BareBox, child: &mut RawElement) -> bool {
   toolkit().is_some_and(|kit| unsafe { kit.push(parent, child) })
}

pub unsafe fn moved_into(mut around: BareBox, element: *const RawElement) -> Option<BareBox> {
   let mut element = unsafe { element.read() };
   append_any(&mut around, &mut element).then_some(around)
}

pub fn push_child(list: *mut c_void, child: &mut RawElement) -> bool {
   toolkit().is_some_and(|kit| unsafe { kit.push_into(list, child) })
}

pub fn words_as_any(text: &str) -> Option<RawElement> {
   toolkit()?.text(text)
}

pub fn block_of_text(title: &str, text: &str) -> Option<BareBox> {
   toolkit().map(|kit| kit.block_of_text(title, text))
}

pub fn store_any(div: BareBox, out: *mut RawElement) {
   if let Some(kit) = toolkit() {
      unsafe { kit.finish(div, out) };
   }
}

pub fn box_as_any(div: BareBox) -> Option<RawElement> {
   div.into_element()
}

pub fn make_bare_button(
   id: &str,
   label: &str,
   variant: ButtonKind,
   size: ButtonHeight,
   called_on_click: *const ClosureTable,
   value: u64,
) -> Option<BareButton> {
   let kit = toolkit()?;
   let called_on_click = Handler::new(kit, called_on_click, value);
   Some(kit.button(id, label, (variant, size), called_on_click))
}

pub fn dress_box(div: &mut BareBox, look: impl FnOnce(&Style)) {
   let style = toolkit().and_then(|kit| unsafe { kit.style(div) });
   if let Some(style) = style {
      look(&style);
   }
}

pub fn absolute(place: impl FnOnce(&Style)) -> Option<BareBox> {
   const ABSOLUTE: u8 = 1;

   let mut div = bare_box()?;
   dress_box(&mut div, |style| {
      style.set(style.at.position, ABSOLUTE);
      place(style);
   });
   Some(div)
}

pub fn covering() -> Option<BareBox> {
   absolute(|style| {
      style.lengths(&style.at.inset, gpui_px(0.0));
      style.lengths(&style.at.size, super::FULL_WIDTH);
   })
}

pub fn placed([left, top, width, height]: [f32; 4]) -> Option<BareBox> {
   absolute(|style| {
      let [above, _, _, before] = style.at.inset;
      let [across, down] = style.at.size;
      for (field, px) in [
         (above, top),
         (before, left),
         (across, width),
         (down, height),
      ] {
         style.length(field, gpui_px(px));
      }
   })
}

#[cfg(all(windows, x86_desktop))]
pub unsafe fn style_behind(div: *mut BareBox, look: impl FnOnce(&Style)) {
   let style = toolkit().and_then(|kit| unsafe { kit.style(div) });
   if let Some(style) = style {
      look(&style);
   }
}

pub fn pointing(div: &mut BareBox) {
   dress_box(div, |s| s.set(s.at.cursor, POINTING_HAND));
}

#[cfg(not(x86_desktop))]
pub const fn ground_on_hover(_div: &mut BareBox, _id: &str, _color: [f32; 4]) {}

#[cfg(not(x86_desktop))]
pub const fn can_dress_on_hover() -> bool {
   false
}

#[cfg(x86_desktop)]
pub fn ground_on_hover(div: &mut BareBox, id: &str, color: [f32; 4]) {
   dress_hover(div, id, |s| s.plain_ground(color));
}

#[cfg(x86_desktop)]
pub fn can_dress_on_hover() -> bool {
   let fresh = toolkit().and_then(FreshStyle::of);
   fresh.is_some() && crate::modal::can_set_box_name()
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
pub fn dress_hover(div: &mut BareBox, id: &str, look: impl FnOnce(&Style)) -> bool {
   const ALIGN: usize = 8;
   let Some(kit) = toolkit() else {
      return false;
   };
   let (Some(hover), Some(fresh)) = (kit.hover, FreshStyle::of(kit)) else {
      return false;
   };
   if !crate::modal::set_box_name(div, id) {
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
