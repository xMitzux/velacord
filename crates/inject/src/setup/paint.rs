use std::{
   ffi::c_void,
   ptr,
};

use windows_sys::Win32::{
   Graphics::{
      Gdi::HDC,
      GdiPlus::{
         DashCapRound,
         FillModeWinding,
         FlushIntentionSync,
         GdipAddPathArc,
         GdipAddPathBezier,
         GdipAddPathEllipse,
         GdipAddPathLine2,
         GdipClosePathFigure,
         GdipCreateBitmapFromStream,
         GdipCreateFont,
         GdipCreateFontFamilyFromName,
         GdipCreateFromHDC,
         GdipCreateLineBrush,
         GdipCreatePath,
         GdipCreatePathGradientFromPath,
         GdipCreatePen2,
         GdipCreateSolidFill,
         GdipDeleteBrush,
         GdipDeleteFont,
         GdipDeleteFontFamily,
         GdipDeleteGraphics,
         GdipDeletePath,
         GdipDeletePen,
         GdipDisposeImage,
         GdipDrawImageRectI,
         GdipDrawPath,
         GdipDrawString,
         GdipFillPath,
         GdipFlush,
         GdipMeasureString,
         GdipRestoreGraphics,
         GdipRotateWorldTransform,
         GdipSaveGraphics,
         GdipScaleWorldTransform,
         GdipSetInterpolationMode,
         GdipSetLinePresetBlend,
         GdipSetPathGradientPresetBlend,
         GdipSetPenDashArray,
         GdipSetPenLineCap197819,
         GdipSetPenLineJoin,
         GdipSetPixelOffsetMode,
         GdipSetSmoothingMode,
         GdipSetTextRenderingHint,
         GdipStringFormatGetGenericTypographic,
         GdipTranslateWorldTransform,
         GdiplusShutdown,
         GdiplusStartup,
         GdiplusStartupInput,
         GpBitmap,
         GpBrush,
         GpGraphics,
         GpPath,
         GpPen,
         InterpolationModeHighQualityBicubic,
         LineCapRound,
         LineJoinRound,
         MatrixOrderPrepend,
         PixelOffsetModeHalf,
         PointF,
         RectF,
         SmoothingModeAntiAlias,
         TextRenderingHintAntiAlias,
         UnitPixel,
         UnitWorld,
         WrapModeTileFlipXY,
      },
   },
   UI::Shell::SHCreateMemStream,
};

use crate::process::wide;

pub const fn see_through(color: u32, light: f32) -> u32 {
   let light = if light < 0.0 {
      0.0
   } else if light > 1.0 {
      1.0
   } else {
      light
   };
   ((light * 255.0) as u32) << 24 | color & 0x00FF_FFFF
}

pub struct Engine(usize);

impl Engine {
   pub fn start() -> Option<Self> {
      let wanted = GdiplusStartupInput {
         GdiplusVersion: 1,
         ..GdiplusStartupInput::default()
      };
      let mut token = 0;
      let answer = unsafe { GdiplusStartup(&raw mut token, &raw const wanted, ptr::null_mut()) };
      (answer == 0).then_some(Self(token))
   }
}

impl Drop for Engine {
   fn drop(&mut self) {
      unsafe { GdiplusShutdown(self.0) };
   }
}

pub struct Picture(*mut GpBitmap);

impl Picture {
   pub fn read(bytes: &[u8]) -> Option<Self> {
      type Release = unsafe extern "system" fn(*mut c_void) -> u32;
      let size = u32::try_from(bytes.len()).ok()?;
      let mut picture = ptr::null_mut();
      let answer = unsafe {
         let stream = SHCreateMemStream(bytes.as_ptr(), size);
         if stream.is_null() {
            return None;
         }
         let answer = GdipCreateBitmapFromStream(stream, &raw mut picture);
         let table = *stream.cast::<*const Release>();
         (*table.add(2))(stream);
         answer
      };
      (answer == 0 && !picture.is_null()).then_some(Self(picture))
   }
}

impl Drop for Picture {
   fn drop(&mut self) {
      unsafe { GdipDisposeImage(self.0.cast()) };
   }
}

pub struct Shape(*mut GpPath);

impl Shape {
   fn new() -> Self {
      let mut path = ptr::null_mut();
      unsafe { GdipCreatePath(FillModeWinding, &raw mut path) };
      Self(path)
   }

   pub fn lines(points: &[(f32, f32)]) -> Self {
      let shape = Self::new();
      let points = points
         .iter()
         .map(|&(x, y)| PointF { X: x, Y: y })
         .collect::<Vec<_>>();
      unsafe { GdipAddPathLine2(shape.0, points.as_ptr(), points.len() as i32) };
      shape
   }

   pub fn curves(from: (f32, f32), parts: &[[(f32, f32); 3]]) -> Self {
      let shape = Self::new();
      let mut at = from;
      for &[one, two, end] in parts {
         unsafe {
            GdipAddPathBezier(
               shape.0, at.0, at.1, one.0, one.1, two.0, two.1, end.0, end.1,
            )
         };
         at = end;
      }
      shape.closed()
   }

   pub fn spark(size: f32) -> Self {
      let tips = [(0.0, -size), (size, 0.0), (0.0, size), (-size, 0.0)];
      let near = |(x, y): (f32, f32)| (x / 3.0, y / 3.0);
      let parts = [0, 1, 2, 3].map(|at| {
         let (tip, next) = (tips[at], tips[(at + 1) % 4]);
         [near(tip), near(next), next]
      });
      Self::curves(tips[0], &parts)
   }

   pub fn disc(x: f32, y: f32, wide: f32, high: f32) -> Self {
      let shape = Self::new();
      unsafe { GdipAddPathEllipse(shape.0, x - wide, y - high, wide * 2.0, high * 2.0) };
      shape
   }

   pub fn card(area: Area, round: f32) -> Self {
      let shape = Self::new();
      let size = round * 2.0;
      let (right, bottom) = (area.x + area.wide - size, area.y + area.high - size);
      for (x, y, turn) in [
         (area.x, area.y, 180.0),
         (right, area.y, 270.0),
         (right, bottom, 0.0),
         (area.x, bottom, 90.0),
      ] {
         unsafe { GdipAddPathArc(shape.0, x, y, size, size, turn, 90.0) };
      }
      shape.closed()
   }

   fn closed(self) -> Self {
      unsafe { GdipClosePathFigure(self.0) };
      self
   }
}

impl Drop for Shape {
   fn drop(&mut self) {
      unsafe { GdipDeletePath(self.0) };
   }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Area {
   pub x:    f32,
   pub y:    f32,
   pub wide: f32,
   pub high: f32,
}

impl Area {
   pub const fn new(x: f32, y: f32, wide: f32, high: f32) -> Self {
      Self { x, y, wide, high }
   }

   pub fn holds(&self, x: f32, y: f32) -> bool {
      (self.x..self.x + self.wide).contains(&x) && (self.y..self.y + self.high).contains(&y)
   }

   pub fn inside(self, by: f32) -> Self {
      Self::new(
         self.x + by,
         self.y + by,
         by.mul_add(-2.0, self.wide),
         by.mul_add(-2.0, self.high),
      )
   }
}

pub struct Brush(*mut GpBrush);

impl Brush {
   pub fn plain(color: u32) -> Self {
      let mut brush = ptr::null_mut();
      unsafe { GdipCreateSolidFill(color, &raw mut brush) };
      Self(brush.cast())
   }

   pub fn between(from: (f32, f32), to: (f32, f32), stops: &[(f32, u32)]) -> Self {
      let [from, to] = [from, to].map(|(x, y)| PointF { X: x, Y: y });
      let (places, colors) = apart(stops);
      let mut brush = ptr::null_mut();
      unsafe {
         GdipCreateLineBrush(
            &raw const from,
            &raw const to,
            colors[0],
            colors[colors.len() - 1],
            WrapModeTileFlipXY,
            &raw mut brush,
         );
         GdipSetLinePresetBlend(brush, colors.as_ptr(), places.as_ptr(), stops.len() as i32);
      }
      Self(brush.cast())
   }

   fn glow(shape: &Shape, stops: &[(f32, u32)]) -> Self {
      let turned = stops
         .iter()
         .rev()
         .map(|&(place, color)| (1.0 - place, color))
         .collect::<Vec<_>>();
      let (places, colors) = apart(&turned);
      let mut brush = ptr::null_mut();
      unsafe {
         GdipCreatePathGradientFromPath(shape.0, &raw mut brush);
         GdipSetPathGradientPresetBlend(
            brush,
            colors.as_ptr(),
            places.as_ptr(),
            stops.len() as i32,
         );
      }
      Self(brush.cast())
   }
}

fn apart(stops: &[(f32, u32)]) -> (Vec<f32>, Vec<u32>) {
   stops.iter().copied().unzip()
}

impl Drop for Brush {
   fn drop(&mut self) {
      unsafe { GdipDeleteBrush(self.0) };
   }
}

pub struct Canvas(*mut GpGraphics);

impl Canvas {
   pub fn on(hdc: HDC) -> Option<Self> {
      let mut graphics = ptr::null_mut();
      let answer = unsafe { GdipCreateFromHDC(hdc, &raw mut graphics) };
      if answer != 0 || graphics.is_null() {
         return None;
      }
      unsafe {
         GdipSetSmoothingMode(graphics, SmoothingModeAntiAlias);
         GdipSetPixelOffsetMode(graphics, PixelOffsetModeHalf);
         GdipSetInterpolationMode(graphics, InterpolationModeHighQualityBicubic);
         GdipSetTextRenderingHint(graphics, TextRenderingHintAntiAlias);
      }
      Some(Self(graphics))
   }

   pub fn scaled(&self, across: f32, down: f32) {
      unsafe { GdipScaleWorldTransform(self.0, across, down, MatrixOrderPrepend) };
   }

   pub fn at(&self, (x, y): (f32, f32), draw: impl FnOnce(&Self)) {
      let mut before = 0;
      unsafe {
         GdipSaveGraphics(self.0, &raw mut before);
         GdipTranslateWorldTransform(self.0, x, y, MatrixOrderPrepend);
      }
      draw(self);
      unsafe { GdipRestoreGraphics(self.0, before) };
   }

   pub fn turned(&self, degrees: f32) {
      unsafe { GdipRotateWorldTransform(self.0, degrees, MatrixOrderPrepend) };
   }

   pub fn picture(&self, picture: &Picture, wide: i32, high: i32) {
      unsafe { GdipDrawImageRectI(self.0, picture.0.cast(), 0, 0, wide, high) };
   }

   pub fn fill(&self, shape: &Shape, color: u32) {
      self.fill_with(shape, &Brush::plain(color));
   }

   pub fn fill_with(&self, shape: &Shape, brush: &Brush) {
      unsafe { GdipFillPath(self.0, brush.0, shape.0) };
   }

   pub fn glow(&self, (x, y): (f32, f32), reach: f32, stops: &[(f32, u32)]) {
      let shape = Shape::disc(x, y, reach, reach);
      self.fill_with(&shape, &Brush::glow(&shape, stops));
   }

   pub fn outline(&self, shape: &Shape, color: u32, width: f32) {
      self.outline_with(shape, &Brush::plain(color), width, &[]);
   }

   pub fn outline_with(&self, shape: &Shape, brush: &Brush, width: f32, dashes: &[f32]) {
      let mut pen: *mut GpPen = ptr::null_mut();
      unsafe {
         GdipCreatePen2(brush.0, width, UnitWorld, &raw mut pen);
         GdipSetPenLineCap197819(pen, LineCapRound, LineCapRound, DashCapRound);
         GdipSetPenLineJoin(pen, LineJoinRound);
         if !dashes.is_empty() {
            GdipSetPenDashArray(pen, dashes.as_ptr(), dashes.len() as i32);
         }
         GdipDrawPath(self.0, pen, shape.0);
         GdipDeletePen(pen);
      }
   }

   pub fn words(&self, words: &str, face: &str, size: f32, at: (f32, f32), color: u32) -> f32 {
      let words = wide(words);
      let count = words.len() as i32 - 1;
      let place = RectF {
         X:      at.0,
         Y:      at.1,
         Width:  0.0,
         Height: 0.0,
      };
      let brush = Brush::plain(color);
      let mut family = ptr::null_mut();
      let mut font = ptr::null_mut();
      let mut format = ptr::null_mut();
      let mut taken = RectF::default();
      unsafe {
         GdipCreateFontFamilyFromName(wide(face).as_ptr(), ptr::null_mut(), &raw mut family);
         if family.is_null() {
            GdipCreateFontFamilyFromName(
               wide("Segoe UI").as_ptr(),
               ptr::null_mut(),
               &raw mut family,
            );
         }
         GdipCreateFont(family, size, 0, UnitPixel, &raw mut font);
         GdipStringFormatGetGenericTypographic(&raw mut format);
         GdipDrawString(
            self.0,
            words.as_ptr(),
            count,
            font,
            &raw const place,
            format,
            brush.0,
         );
         GdipMeasureString(
            self.0,
            words.as_ptr(),
            count,
            font,
            &raw const place,
            format,
            &raw mut taken,
            ptr::null_mut(),
            ptr::null_mut(),
         );
         GdipDeleteFont(font);
         GdipDeleteFontFamily(family);
      }
      taken.Width
   }
}

impl Drop for Canvas {
   fn drop(&mut self) {
      unsafe {
         GdipFlush(self.0, FlushIntentionSync);
         GdipDeleteGraphics(self.0);
      }
   }
}
