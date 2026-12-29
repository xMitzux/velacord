use phoenix_sigs::locate::gpui_layout::{
   StyleOffsets,
   TextLine,
};

use super::{
   raw::{
      TextRef,
      gpui_px,
   },
   toolkit::layout,
};

pub const ALIGN_START: u8 = 2;
pub const ALIGN_CENTER: u8 = 4;
pub const ALIGN_STRETCH: u8 = 6;
pub const JUSTIFY_END: u8 = 3;
pub const JUSTIFY_BETWEEN: u8 = 6;
pub const DISPLAY_FLEX: u8 = 1;
pub const WRAP: u8 = 1;
pub const NO_WRAP_TEXT: u8 = 1;
pub const ITALIC: u8 = 1;
pub const ABSOLUTE: u8 = 1;
pub const HIDDEN: u8 = 2;
pub const POINTING_HAND: u8 = 5;

const NOTHING: u8 = 0;
const SET: u32 = 1;
const SOLID: u64 = 0;

#[repr(C)]
struct Given<T>(u32, T);

#[repr(C)]
struct Fill {
   kind:  u64,
   color: [f32; 4],
   rest:  [u64; 6],
}

pub struct Style {
   start:  *mut u8,
   pub at: &'static StyleOffsets,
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

   pub fn pad_xy(&self, across: f32, down: f32) {
      let [top, right, bottom, left] = self.at.padding;
      self.lengths(&[right, left], gpui_px(across));
      self.lengths(&[top, bottom], gpui_px(down));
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
      if let (Some(field), Some(weight)) = (self.at.text.weight, weight) {
         self.float(field, weight);
      }
   }

   pub fn text_line(&self, line: TextLine, thickness: f32) {
      self.put(line.start + line.color, [0_u32; 5]);
      self.put(line.start + line.thickness, thickness);
      if let Some(wavy) = line.wave {
         self.set(line.start + wavy, NOTHING);
      }
   }

   pub fn shared_string(&self, field: usize, text: TextRef) {
      self.put(field, text);
   }

   pub fn solid_background(&self, color: [f32; 4]) {
      self.put(self.at.background, Fill {
         kind: SOLID,
         color,
         rest: [0; 6],
      });
   }
}
