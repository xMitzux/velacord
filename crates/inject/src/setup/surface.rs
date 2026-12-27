use std::{
   ffi::c_void,
   ptr,
};

use windows_sys::Win32::{
   Foundation::SIZE,
   Graphics::Gdi::{
      AC_SRC_OVER,
      ANSI_CHARSET,
      AlphaBlend,
      BI_RGB,
      BITMAPINFO,
      BITMAPINFOHEADER,
      BLENDFUNCTION,
      BitBlt,
      CLEARTYPE_QUALITY,
      CLIP_DEFAULT_PRECIS,
      CreateCompatibleDC,
      CreateDIBSection,
      CreateFontW,
      DEFAULT_PITCH,
      DIB_RGB_COLORS,
      DeleteDC,
      DeleteObject,
      FW_NORMAL,
      GetTextExtentPoint32W,
      HBITMAP,
      HDC,
      HGDIOBJ,
      OUT_DEFAULT_PRECIS,
      SRCCOPY,
      SelectObject,
      SetBkMode,
      SetTextColor,
      TRANSPARENT,
      TextOutW,
   },
};

use crate::process::wide;

pub struct Surface {
   pub hdc:  HDC,
   pub wide: i32,
   pub high: i32,
   bitmap:   HBITMAP,
   before:   HGDIOBJ,
   pixels:   *mut c_void,
}

impl Surface {
   pub fn new(wide: i32, high: i32) -> Option<Self> {
      let info = BITMAPINFO {
         bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: wide,
            biHeight: -high,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..BITMAPINFOHEADER::default()
         },
         ..BITMAPINFO::default()
      };
      let mut pixels = ptr::null_mut();
      unsafe {
         let hdc = CreateCompatibleDC(ptr::null_mut());
         if hdc.is_null() {
            return None;
         }
         let bitmap = CreateDIBSection(
            hdc,
            &raw const info,
            DIB_RGB_COLORS,
            &raw mut pixels,
            ptr::null_mut(),
            0,
         );
         if bitmap.is_null() {
            DeleteDC(hdc);
            return None;
         }
         let before = SelectObject(hdc, bitmap);
         SetBkMode(hdc, TRANSPARENT as i32);
         Some(Self {
            hdc,
            wide,
            high,
            bitmap,
            before,
            pixels,
         })
      }
   }

   pub fn copy_to(&self, target: HDC) {
      unsafe { BitBlt(target, 0, 0, self.wide, self.high, self.hdc, 0, 0, SRCCOPY) };
   }

   pub fn shine_over(&self, target: &Self, light: f32) {
      let how = BLENDFUNCTION {
         BlendOp:             AC_SRC_OVER as u8,
         BlendFlags:          0,
         SourceConstantAlpha: (light.clamp(0.0, 1.0) * 255.0) as u8,
         AlphaFormat:         0,
      };
      let (wide, high) = (self.wide, self.high);
      unsafe {
         AlphaBlend(
            target.hdc, 0, 0, wide, high, self.hdc, 0, 0, wide, high, how,
         )
      };
   }

   #[cfg(test)]
   pub fn pixels(&self) -> &[u8] {
      let count = (self.wide * self.high * 4) as usize;
      unsafe { std::slice::from_raw_parts(self.pixels.cast(), count) }
   }
}

impl Drop for Surface {
   fn drop(&mut self) {
      self.pixels = ptr::null_mut();
      unsafe {
         SelectObject(self.hdc, self.before);
         DeleteObject(self.bitmap);
         DeleteDC(self.hdc);
      }
   }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Weight {
   Plain,
   Strong,
}

pub struct Letters {
   hdc:    HDC,
   font:   HGDIOBJ,
   before: HGDIOBJ,
   scale:  f32,
}

impl Letters {
   pub fn on(hdc: HDC, weight: Weight, size: f32, scale: f32) -> Self {
      let face = match weight {
         Weight::Plain => "Segoe UI",
         Weight::Strong => "Segoe UI Semibold",
      };
      unsafe {
         let font = CreateFontW(
            -(size * scale).round() as i32,
            0,
            0,
            0,
            FW_NORMAL as i32,
            0,
            0,
            0,
            ANSI_CHARSET.into(),
            OUT_DEFAULT_PRECIS.into(),
            CLIP_DEFAULT_PRECIS.into(),
            CLEARTYPE_QUALITY.into(),
            DEFAULT_PITCH.into(),
            wide(face).as_ptr(),
         );
         let before = SelectObject(hdc, font);
         Self {
            hdc,
            font,
            before,
            scale,
         }
      }
   }

   pub fn wide(&self, words: &str) -> f32 {
      let words = words.encode_utf16().collect::<Vec<_>>();
      let mut size = SIZE::default();
      unsafe { GetTextExtentPoint32W(self.hdc, words.as_ptr(), words.len() as i32, &raw mut size) };
      size.cx as f32 / self.scale
   }

   pub fn lines(&self, words: &str, room: f32) -> Vec<String> {
      let mut lines = vec![String::new()];
      for word in words.split(' ') {
         let last = lines.len() - 1;
         let longer = if lines[last].is_empty() {
            word.to_owned()
         } else {
            format!("{} {word}", lines[last])
         };
         if lines[last].is_empty() || self.wide(&longer) <= room {
            lines[last] = longer;
         } else {
            lines.push(word.to_owned());
         }
      }
      for line in &mut lines {
         self.shorten(line, room);
      }
      lines
   }

   pub fn shorten(&self, line: &mut String, room: f32) {
      if self.wide(line) <= room {
         return;
      }
      while !line.is_empty() && self.wide(&format!("{line}…")) > room {
         line.pop();
      }
      line.push('…');
   }

   pub fn draw(&self, words: &str, x: f32, y: f32, color: u32) {
      let words = words.encode_utf16().collect::<Vec<_>>();
      let [_, red, green, blue] = color.to_be_bytes();
      unsafe {
         SetTextColor(self.hdc, u32::from_le_bytes([red, green, blue, 0]));
         TextOutW(
            self.hdc,
            (x * self.scale).round() as i32,
            (y * self.scale).round() as i32,
            words.as_ptr(),
            words.len() as i32,
         );
      }
   }
}

impl Drop for Letters {
   fn drop(&mut self) {
      unsafe {
         SelectObject(self.hdc, self.before);
         DeleteObject(self.font);
      }
   }
}
