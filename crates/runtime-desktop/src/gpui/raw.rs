use std::{
   collections::HashSet,
   ffi::c_void,
   ptr,
   sync::{
      LazyLock,
      Mutex,
   },
};

use phoenix_sigs::layout;
use phoenix_themes::Color;

use super::toolkit::{
   Toolkit,
   discords_alloc,
   toolkit,
};
use crate::{
   host::words_at,
   mana_theme::color_as_hsla,
   switches::locked,
};

pub type BareBox = Scratch<{ layout::BOX_SPACE }>;
pub type BareButton = Scratch<{ layout::SCRATCH_BYTES }>;
pub type IdSpace = Scratch<0x30>;

#[repr(C, align(16))]
pub struct Scratch<const N: usize>([u8; N]);

impl<const N: usize> Scratch<N> {
   pub const fn zeroed() -> Self {
      Self([0; N])
   }

   pub fn built(build: impl FnOnce(*mut Self) -> *mut Self) -> Self {
      let mut place = Self::zeroed();
      build(&raw mut place);
      place
   }

   pub const fn bytes(&self) -> &[u8; N] {
      &self.0
   }

   pub const fn as_ptr(&self) -> *const u8 {
      (&raw const self.0).cast()
   }

   pub const fn as_mut_ptr(&mut self) -> *mut u8 {
      (&raw mut self.0).cast()
   }

   pub fn put<T>(&mut self, at: usize, value: T) {
      let place = self
         .0
         .get_mut(at..)
         .filter(|rest| size_of::<T>() <= rest.len());
      if let Some(place) = place {
         unsafe { place.as_mut_ptr().cast::<T>().write_unaligned(value) };
      }
   }

   pub fn pointer(&self, at: usize) -> *mut u8 {
      let word = self.0.get(at..).and_then(<[u8]>::first_chunk);
      word.map_or(ptr::null_mut(), |word| {
         ptr::with_exposed_provenance_mut(usize::from_ne_bytes(*word))
      })
   }
}

#[repr(C, align(8))]
pub struct RawElement(pub(crate) [u8; layout::ELEMENT_SPACE]);

impl RawElement {
   pub fn built(build: impl FnOnce(*mut Self) -> *mut Self) -> Self {
      let mut place = Self([0; layout::ELEMENT_SPACE]);
      build(&raw mut place);
      place
   }
}

#[repr(C)]
pub struct TextRef {
   pub tag: u8,
   _short:  [u8; 7],
   pub ptr: *const u8,
   pub len: usize,
}

impl TextRef {
   pub const STATIC: u8 = 0x18;
   pub const ARC: u8 = 0x19;
   const COUNTS: usize = 16;

   const fn new(tag: u8, ptr: *const u8, len: usize) -> Self {
      Self {
         tag,
         _short: [0; 7],
         ptr,
         len,
      }
   }

   pub const fn from_static(text: &'static str) -> Self {
      Self::new(Self::STATIC, text.as_ptr(), text.len())
   }

   pub fn from_str(text: &str) -> Self {
      Self::counted(text).unwrap_or_else(|| Self::from_static(intern_str(text)))
   }

   fn counted(text: &str) -> Option<Self> {
      let bytes = (Self::COUNTS + text.len()).next_multiple_of(align_of::<usize>());
      let block = discords_alloc(bytes, align_of::<usize>()).filter(|block| !block.is_null())?;
      unsafe {
         block.cast::<[usize; 2]>().write_unaligned([1; 2]);
         let start = block.add(Self::COUNTS);
         ptr::copy_nonoverlapping(text.as_ptr(), start, text.len());
      }
      Some(Self::new(Self::ARC, block, text.len()))
   }

   pub unsafe fn text(&self) -> Option<&str> {
      let (start, len) = match self.tag {
         Self::STATIC => (self.ptr, self.len),
         Self::ARC if !self.ptr.is_null() => (self.ptr.wrapping_add(Self::COUNTS), self.len),
         short if short < Self::STATIC => {
            let start = ptr::from_ref(self).cast::<u8>();
            (start.wrapping_add(1), short.into())
         },
         _ => return None,
      };
      unsafe { words_at(start, len) }
   }
}

pub unsafe fn shared_words(text: *const TextRef) -> Option<String> {
   let text = unsafe { text.as_ref() }?;
   unsafe { text.text() }.map(str::to_owned)
}

pub fn intern_str(text: &str) -> &'static str {
   static KEPT: LazyLock<Mutex<HashSet<&'static str>>> = LazyLock::new(Mutex::default);
   let mut kept = locked(&KEPT);
   if let Some(&same) = kept.get(text) {
      return same;
   }
   let text: &'static str = Box::leak(Box::from(text));
   kept.insert(text);
   text
}

#[repr(C)]
pub struct RcParts {
   strong: usize,
   weak:   usize,
   value:  u64,
}

impl RcParts {
   pub const fn counted(count: usize, value: u64) -> Self {
      Self {
         strong: count,
         weak: count,
         value,
      }
   }
}

pub fn lasting_rc_number(value: u64) -> *mut RcParts {
   Box::into_raw(Box::new(RcParts::counted(usize::MAX / 4, value)))
}

pub fn new_rc_number(value: u64) -> Option<*mut RcParts> {
   toolkit().map(|kit| kit.shared(value))
}

pub fn new_rc_box<T>(capture: Box<T>) -> Option<*mut RcParts> {
   let kit = toolkit()?;
   let capture = Box::into_raw(capture).expose_provenance();
   Some(kit.shared(capture as u64))
}

#[repr(C)]
pub struct ClosureTable {
   pub drop_in_place: *const c_void,
   pub size:          usize,
   pub align:         usize,
   pub run_once:      *const c_void,
   pub run_again:     *const c_void,
   pub call:          *const c_void,
   pub extra:         *const c_void,
}

unsafe impl Sync for ClosureTable {}
unsafe impl Send for ClosureTable {}

impl ClosureTable {
   const fn new(drop: *const c_void, call: *const c_void, size: usize, align: usize) -> Self {
      Self {
         drop_in_place: drop,
         size,
         align,
         run_once: call,
         run_again: call,
         call,
         extra: ptr::null(),
      }
   }

   pub const fn sized(call: *const c_void, size: usize, align: usize) -> Self {
      Self::new(ptr::null(), call, size, align)
   }

   pub const fn holding<T>(call: *const c_void) -> Self {
      Self::sized(call, size_of::<T>(), align_of::<T>())
   }

   pub const fn for_u64(call: *const c_void) -> Self {
      Self::holding::<u64>(call)
   }

   pub const fn owning<T>(call: *const c_void) -> Self {
      Self {
         drop_in_place: free_kept::<T> as *const c_void,
         ..Self::for_u64(call)
      }
   }

   pub const fn zst(call: *const c_void) -> Self {
      Self::new(keep_data as *const c_void, call, 0, 1)
   }
}

pub const unsafe extern "C" fn keep_data(_: *mut u8) {}

unsafe extern "C" fn free_kept<T>(kept: *mut *mut T) {
   drop(unsafe { Box::from_raw(kept.read()) });
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Handler {
   capture: *mut RcParts,
   table:   *const ClosureTable,
}

impl Handler {
   pub fn new(kit: &Toolkit, table: *const ClosureTable, value: u64) -> Self {
      Self {
         capture: kit.shared(value),
         table,
      }
   }
}

const PIXELS: u64 = 0;
const REMS: u64 = 1;
const SHARE: u64 = 2;
const ROOT_PX: f32 = 16.0;

pub const FULL_WIDTH: u64 = share_done(1.0);

const fn length(number: f32, unit: u64) -> u64 {
   (number.to_bits() as u64) << 32 | unit
}

pub const fn gpui_px(pixels: f32) -> u64 {
   length(pixels, PIXELS)
}

pub const fn gpui_rems(rems: f32) -> u64 {
   length(rems, REMS)
}

pub const fn zoomed(pixels: f32) -> u64 {
   gpui_rems(pixels / ROOT_PX)
}

pub const fn share_done(share: f32) -> u64 {
   length(share, SHARE)
}

pub fn argb_as_hsla(argb: u32) -> [f32; 4] {
   let [alpha, r, g, b] = argb.to_be_bytes();
   let a = if alpha == 0 && argb != 0 {
      u8::MAX
   } else {
      alpha
   };
   color_as_hsla(Color { r, g, b, a })
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn a_text_is_read_in_each_of_its_forms() {
      const HELD: &[u8; 21] = b"0123456789abcdefhello";
      let counted = TextRef::new(TextRef::ARC, HELD.as_ptr(), 5);
      assert_eq!(unsafe { counted.text() }, Some("hello"));
      let fixed = TextRef::from_static("fixed");
      assert_eq!(
         unsafe { shared_words(&raw const fixed) }.as_deref(),
         Some("fixed")
      );
      let mut short = TextRef::new(3, ptr::null(), 0);
      short._short[..3].copy_from_slice(b"abc");
      assert_eq!(unsafe { short.text() }, Some("abc"));
   }

   #[test]
   fn a_text_that_is_none_reads_as_nothing() {
      let unknown = TextRef::new(0x1A, b"x".as_ptr(), 1);
      let broken = TextRef::new(TextRef::STATIC, b"\xFF".as_ptr(), 1);
      let empty = TextRef::new(TextRef::STATIC, ptr::null(), 4);
      let uncounted = TextRef::new(TextRef::ARC, ptr::null(), 4);
      for text in [unknown, broken, empty, uncounted] {
         assert_eq!(unsafe { shared_words(&raw const text) }, None);
      }
      assert_eq!(unsafe { shared_words(ptr::null()) }, None);
   }

   #[test]
   fn the_same_text_is_kept_once() {
      let one = intern_str(&["kept", "once"].join("-"));
      let two = intern_str("kept-once");
      assert!(ptr::eq(one, two));
   }

   #[test]
   fn nothing_is_written_past_the_end() {
      let mut place = Scratch::<8>::zeroed();
      place.put(4, 7_u32);
      place.put(5, u32::MAX);
      place.put(usize::MAX, u32::MAX);
      assert_eq!(place.bytes(), &[0, 0, 0, 0, 7, 0, 0, 0]);
      place.put(0, 0x40_usize);
      assert_eq!(place.pointer(0).addr(), 0x40);
      assert!(place.pointer(1).is_null());
   }

   #[test]
   fn lengths_carry_their_unit() {
      assert_eq!(FULL_WIDTH, 0x3F80_0000_0000_0002);
      assert_eq!(gpui_px(1.0), 0x3F80_0000_0000_0000);
      assert_eq!(zoomed(16.0), gpui_rems(1.0));
      assert_eq!(gpui_rems(1.0), 0x3F80_0000_0000_0001);
   }

   #[test]
   fn colors_turn_into_hue_strength_and_light() {
      let near = |argb: u32, wanted: [f32; 4]| {
         let got = argb_as_hsla(argb);
         let close = got
            .iter()
            .zip(wanted)
            .all(|(one, two)| (one - two).abs() < 0.001);
         assert!(close, "{argb:#x}: {got:?}");
      };
      near(0xFFFF_0000, [0.0, 1.0, 0.5, 1.0]);
      near(0xFF00_FF00, [1.0 / 3.0, 1.0, 0.5, 1.0]);
      near(0xFF00_00FF, [2.0 / 3.0, 1.0, 0.5, 1.0]);
      near(0xFFFF_0080, [0.9163, 1.0, 0.5, 1.0]);
      near(0x80FF_FFFF, [0.0, 0.0, 1.0, 0.502]);
      near(0x00FF_FFFF, [0.0, 0.0, 1.0, 1.0]);
      near(0, [0.0; 4]);
   }
}
