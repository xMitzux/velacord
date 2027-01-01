use phoenix_sigs::locate::gpui_layout::{
   LineOfText,
   StylePlaces,
};

use super::{
   raw::{
      TextRef,
      gpui_px,
   },
   toolkit::layout,
};

pub const STARTING_ITEMS: u8 = 2;
pub const CENTERED_ITEMS: u8 = 4;
pub const STRETCHED_ITEMS: u8 = 6;
pub const END_PACKED: u8 = 3;
pub const JUSTIFY_BETWEEN: u8 = 6;
pub const FLEX_DISPLAY: u8 = 1;
pub const WRAP: u8 = 1;
pub const NO_WRAP_TEXT: u8 = 1;
pub const ITALIC: u8 = 1;
pub const ABSOLUTE: u8 = 1;
pub const HIDDEN: u8 = 2;
pub const POINTING_HAND: u8 = 5;

const NOTHING: u8 = 0;
const SET: u32 = 1;
const SOLID: u64 = 0;
const FADING: u32 = 1;

#[repr(C)]
struct Given<T>(u32, T);

#[repr(C)]
struct Fill {
   kind:  u64,
   color: [f32; 4],
   rest:  [u64; 6],
}

#[repr(C)]
struct Fade {
   kind:  u32,
   space: u32,
   solid: [f32; 4],
   angle: f32,
   stops: [([f32; 4], f32); 2],
   rest:  u32,
}

pub struct Style {
   start:  *mut u8,
   pub at: &'static StylePlaces,
}

impl Style {
   pub fn over(start: *mut u8) -> Option<Self> {
      let at = &layout()?.style;
      (!start.is_null()).then_some(Self { start, at })
   }

   pub const fn start(&self) -> *mut u8 {
      self.start
   }

   fn place<T>(&self, field: usize) -> Option<*mut T> {
      let end = field.checked_add(size_of::<T>())?;
      (end <= self.at.bytes).then(|| self.start.wrapping_add(field).cast())
   }

   fn get<T: Copy>(&self, field: usize) -> Option<T> {
      let place = self.place::<T>(field)?;
      Some(unsafe { place.read_unaligned() })
   }

   fn put<T>(&self, field: usize, value: T) {
      if let Some(place) = self.place::<T>(field) {
         unsafe { place.write_unaligned(value) };
      }
   }

   pub fn read(&self, field: usize) -> u8 {
      self.get(field).unwrap_or_default()
   }

   pub fn read_length(&self, field: usize) -> u64 {
      self.get(field).unwrap_or_default()
   }

   #[cfg(x86_desktop)]
   pub fn read_solid_background(&self) -> Option<[f32; 4]> {
      let start = self.place::<Fill>(self.at.background)?;
      let (kind, color) = unsafe {
         (
            (&raw const (*start).kind).read_unaligned(),
            (&raw const (*start).color).read_unaligned(),
         )
      };
      (kind == SOLID).then_some(color)
   }

   pub fn set(&self, field: usize, value: u8) {
      self.put(field, value);
   }

   pub fn length(&self, field: usize, length: u64) {
      self.put(field, length);
   }

   pub fn lengths(&self, fields: &[usize], length: u64) {
      for field in fields {
         self.put(*field, length);
      }
   }

   pub fn size(&self, [wide, tall]: [u64; 2]) {
      self.length(self.at.size[0], wide);
      self.length(self.at.size[1], tall);
   }

   pub fn wide(&self, length: u64) {
      self.length(self.at.size[0], length);
   }

   pub fn place_at(&self, left: u64, top: u64) {
      self.set(self.at.position, ABSOLUTE);
      self.length(self.at.inset[0], top);
      self.length(self.at.inset[3], left);
   }

   pub fn round(&self, pixels: f32) {
      self.lengths(&self.at.border.corners, gpui_px(pixels));
   }

   pub fn outline(&self, color: [f32; 4]) {
      self.lengths(&self.at.border.widths, gpui_px(1.0));
      self.hsla(self.at.border.color, color);
   }

   pub fn pad(&self, pixels: f32) {
      self.lengths(&self.at.padding, gpui_px(pixels));
   }

   pub fn inset_both(&self, across: f32, down: f32) {
      let [top, right, bottom, left] = self.at.padding;
      self.lengths(&[right, left], gpui_px(across));
      self.lengths(&[top, bottom], gpui_px(down));
   }

   #[cfg(x86_desktop)]
   pub fn pad_sides(&self, sides: [f32; 4]) {
      for (field, pixels) in self.at.padding.into_iter().zip(sides) {
         self.length(field, gpui_px(pixels));
      }
   }

   pub fn square(&self, pixels: f32) {
      self.size([gpui_px(pixels); 2]);
   }

   pub fn letters(&self, [size, line]: [f32; 2], color: [f32; 4]) {
      self.length(self.at.text.size, gpui_px(size));
      self.length(self.at.text.height_of_line, gpui_px(line));
      self.hsla(self.at.text.color, color);
   }

   pub fn pointer(&self) {
      self.set(self.at.cursor, POINTING_HAND);
   }

   pub fn shrink(&self, share: f32) {
      self.float(self.at.flex.shrink, share);
   }

   pub fn shrinks_to_nothing(&self) {
      self.length(self.at.min_size[0], gpui_px(0.0));
      self.shrink(1.0);
   }

   pub fn hsla(&self, field: usize, color: [f32; 4]) {
      self.put(field, Given(SET, color));
   }

   pub fn float(&self, field: usize, number: f32) {
      self.put(field, Given(SET, number));
   }

   pub fn weight(&self, weight: Option<f32>) {
      if let Some((field, weight)) = self.at.text.weight.zip(weight) {
         self.float(field, weight);
      }
   }

   pub fn line_of_text(&self, line: LineOfText) {
      let LineOfText {
         start,
         color,
         thickness,
         wave,
      } = line;
      self.put(start + color, [0_u32; 5]);
      self.put(start + thickness, 1_f32);
      if let Some(wave) = wave {
         self.set(start + wave, NOTHING);
      }
   }

   pub fn text_that_is_shared(&self, field: usize, text: TextRef) {
      self.put(field, text);
   }

   pub fn fading_ground(&self, angle: f32, [from, to]: [[f32; 4]; 2]) {
      const { assert!(size_of::<Fade>() == size_of::<Fill>()) };
      self.put(self.at.background, Fade {
         kind: FADING,
         space: 0,
         solid: [0.0; 4],
         angle,
         stops: [(from, 0.0), (to, 1.0)],
         rest: 0,
      });
   }

   pub fn plain_ground(&self, color: [f32; 4]) {
      self.put(self.at.background, Fill {
         kind: SOLID,
         color,
         rest: [0; 6],
      });
   }
}
