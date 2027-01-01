#![expect(
   clippy::cast_possible_truncation,
   clippy::cast_possible_wrap,
   clippy::cast_precision_loss,
   clippy::cast_sign_loss,
   reason = "pixels of a window stay far below 2^24"
)]

use std::{
   ffi::c_void,
   ptr,
   slice,
};

use image::{
   RgbImage,
   imageops::{
      self,
      FilterType,
   },
};
use phoenix_runtime::{
   LockFace,
   LockMood,
};
use windows_sys::Win32::{
   Foundation::{
      RECT,
      SIZE,
   },
   Graphics::Gdi::{
      ANTIALIASED_QUALITY,
      BI_RGB,
      BITMAPINFO,
      BITMAPINFOHEADER,
      BitBlt,
      CLIP_DEFAULT_PRECIS,
      CreateCompatibleDC,
      CreateDIBSection,
      CreateFontW,
      DEFAULT_CHARSET,
      DIB_RGB_COLORS,
      DT_CENTER,
      DT_END_ELLIPSIS,
      DT_NOPREFIX,
      DT_SINGLELINE,
      DT_VCENTER,
      DeleteDC,
      DeleteObject,
      DrawTextW,
      GdiFlush,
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
   },
};

use super::canvas::{
   Area,
   Canvas,
   Tone,
   from_card,
   from_line,
};

const NIGHT: &[u8] = include_bytes!("../night.jpg");

const BAR: f32 = 32.0;
const BUTTON_OF_WINDOW: f32 = 46.0;
const WIDEST_CARD: f32 = 380.0;
const LOW_WINDOW: f32 = 460.0;
const ROUND_CARD: f32 = 16.0;
const ROUND: f32 = 8.0;
const DOT: f32 = 4.2;
const DOT_STEP: f32 = 14.5;

const STARLIGHT: u32 = 0x00F3_F1FB;
const MIST: u32 = 0x00C3_C4DE;
const FAINT: u32 = 0x0096_98BC;
const VIOLET: u32 = 0x007D_52E6;
const BLUE: u32 = 0x003A_72DC;
const LILAC: u32 = 0x00B3_A0FF;
const RED: u32 = 0x00ED_4245;
const RED_TEXT: u32 = 0x00FF_7B7E;
const DEEP: u32 = 0x0008_091C;
const WHITE: u32 = 0x00FF_FFFF;

const LOST_BUTTON: &str = "Restart Discord";
const BUSY_BUTTON: &str = "Checking\u{2026}";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spot {
   Field,
   Button,
   Shrink,
   Grow,
   Close,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plan {
   pub card:   Area,
   icon:       Option<Area>,
   title:      Area,
   line:       Area,
   pub field:  Area,
   pub button: Area,
   message:    Area,
   windows:    [(Spot, Area); 3],
   pub bar:    f32,
   scale:      f32,
}

impl Plan {
   pub fn new([wide, high]: [i32; 2], scale: f32) -> Self {
      let (wide, high) = (wide as f32 / scale, high as f32 / scale);
      let is_low = high < LOW_WINDOW;
      let card_wide = WIDEST_CARD.min(wide - 32.0).max(200.0);
      let pad = if card_wide < 300.0 { 16.0 } else { 30.0 };
      let room = 2.0_f32.mul_add(-pad, card_wide);
      let top = if is_low { 22.0 } else { 34.0 };

      let mut down = top;
      let icon = (!is_low).then(|| {
         let icon = Area::new((card_wide - 60.0) / 2.0, down, 60.0, 60.0);
         down += 60.0 + 12.0;
         icon
      });
      let mut row = |tall: f32, gap: f32| {
         let area = Area::new(pad, down, room, tall);
         down += tall + gap;
         area
      };
      let title = row(28.0, 3.0);
      let line = row(19.0, if is_low { 12.0 } else { 17.0 });
      let field = row(47.0, 10.0);
      let button = row(41.0, if is_low { 8.0 } else { 12.0 });
      let message = row(18.0, if is_low { 14.0 } else { 22.0 });
      let card_high = down;

      let at = (
         ((wide - card_wide) / 2.0 * scale).round(),
         ((high - card_high) / 2.0).max(if is_low { BAR } else { 0.0 }) * scale,
      );
      let place = |area: Area| {
         Area::new(
            area.x.mul_add(scale, at.0).round(),
            area.y.mul_add(scale, at.1).round(),
            (area.wide * scale).round(),
            (area.high * scale).round(),
         )
      };
      let window = |from_right: f32| {
         Area::new(
            BUTTON_OF_WINDOW.mul_add(-from_right, wide) * scale,
            0.0,
            BUTTON_OF_WINDOW * scale,
            BAR * scale,
         )
      };
      Self {
         card: place(Area::new(0.0, 0.0, card_wide, card_high)),
         icon: icon.map(place),
         title: place(title),
         line: place(line),
         field: place(field),
         button: place(button),
         message: place(message),
         windows: [
            (Spot::Shrink, window(3.0)),
            (Spot::Grow, window(2.0)),
            (Spot::Close, window(1.0)),
         ],
         bar: BAR * scale,
         scale,
      }
   }

   pub const fn scale(&self) -> f32 {
      self.scale
   }

   pub fn at(&self, x: f32, y: f32) -> Option<Spot> {
      let inside = [(Spot::Field, self.field), (Spot::Button, self.button)];
      let all = self.windows.iter().chain(&inside);
      all.copied()
         .find(|(_, area)| area.holds(x, y))
         .map(|(spot, _)| spot)
   }
}

pub struct View {
   pub count:   usize,
   pub whole:   bool,
   pub text:    String,
   pub mood:    LockMood,
   pub focused: bool,
   pub caret:   bool,
   pub over:    Option<Spot>,
   pub down:    bool,
   pub shift:   f32,
   pub zoomed:  bool,
}

pub struct Sheet {
   dc:       HDC,
   bitmap:   HBITMAP,
   before:   HGDIOBJ,
   pixels:   *mut u32,
   pub size: [i32; 2],
}

impl Sheet {
   pub fn new([wide, high]: [i32; 2]) -> Option<Self> {
      if wide <= 0 || high <= 0 {
         return None;
      }
      let mut about: BITMAPINFO = unsafe { std::mem::zeroed() };
      about.bmiHeader = BITMAPINFOHEADER {
         biSize: size_of::<BITMAPINFOHEADER>() as u32,
         biWidth: wide,
         biHeight: -high,
         biPlanes: 1,
         biBitCount: 32,
         biCompression: BI_RGB,
         ..unsafe { std::mem::zeroed() }
      };
      let mut pixels = ptr::null_mut::<c_void>();
      unsafe {
         let dc = CreateCompatibleDC(ptr::null_mut());
         if dc.is_null() {
            return None;
         }
         let bitmap = CreateDIBSection(
            dc,
            &raw const about,
            DIB_RGB_COLORS,
            &raw mut pixels,
            ptr::null_mut(),
            0,
         );
         if bitmap.is_null() || pixels.is_null() {
            DeleteDC(dc);
            return None;
         }
         let before = SelectObject(dc, bitmap);
         SetBkMode(dc, TRANSPARENT as i32);
         Some(Self {
            dc,
            bitmap,
            before,
            pixels: pixels.cast(),
            size: [wide, high],
         })
      }
   }

   pub fn canvas(&mut self) -> Canvas<'_> {
      let [wide, high] = self.size.map(|side| side as usize);
      unsafe { GdiFlush() };
      Canvas {
         pixels: unsafe { slice::from_raw_parts_mut(self.pixels, wide * high) },
         wide,
         high,
      }
   }

   pub fn show_on(&self, dc: HDC) {
      let [wide, high] = self.size;
      unsafe { BitBlt(dc, 0, 0, wide, high, self.dc, 0, 0, SRCCOPY) };
   }
}

impl Drop for Sheet {
   fn drop(&mut self) {
      unsafe {
         SelectObject(self.dc, self.before);
         DeleteObject(self.bitmap);
         DeleteDC(self.dc);
      }
   }
}

pub struct Backdrop {
   pub size: [i32; 2],
   pub plan: Plan,
   plain:    Vec<u32>,
   glass:    Vec<u32>,
}

pub fn picture_of(face: &LockFace) -> RgbImage {
   let own = face.picture.as_ref().and_then(|path| {
      crate::picture::read(path)
         .inspect_err(|err| log::warn!("lock screen: the own picture can't be shown: {err}"))
         .ok()
   });
   let night = || {
      image::load_from_memory(NIGHT)
         .inspect_err(|err| log::warn!("lock screen: the night sky can't be shown: {err}"))
         .ok()
   };
   own.or_else(night).map_or_else(
      || RgbImage::from_pixel(1, 1, image::Rgb([8, 9, 28])),
      |all| all.to_rgb8(),
   )
}

impl Backdrop {
   pub fn new(picture: &RgbImage, is_own: bool, size: [i32; 2], scale: f32) -> Self {
      let plan = Plan::new(size, scale);
      let [wide, high] = size.map(|side| side.max(1) as u32);
      let filled = filled(picture, wide, high);
      let mut plain = packed(&filled);
      let card = plan.card;
      let mut canvas = Canvas {
         pixels: &mut plain,
         wide:   wide as usize,
         high:   high as usize,
      };
      if is_own {
         let whole = Area::new(0.0, 0.0, wide as f32, high as f32);
         canvas.paint(whole, |_, _| -1.0, |_, _| Tone(DEEP, 0.28));
      }
      let below = card.moved(0.0, 16.0 * scale);
      canvas.shadow(
         below,
         ROUND_CARD * scale,
         56.0 * scale,
         Tone(0x0002_0209, 0.5),
      );
      Self {
         size,
         plan,
         plain,
         glass: glass(&filled, card, scale),
      }
   }

   pub fn draw(&self, sheet: &mut Sheet, face: &LockFace, view: &View) {
      let plan = &self.plan;
      let shift = (view.shift * plan.scale).round();
      let mut canvas = sheet.canvas();
      canvas.pixels.copy_from_slice(&self.plain);
      self.lay_glass(&mut canvas, shift);
      if let Some(icon) = plan.icon {
         padlock(&mut canvas, icon.moved(shift, 0.0), plan.scale);
      }
      field(&mut canvas, plan, view, shift);
      button(&mut canvas, plan, view, shift);
      windows(&mut canvas, plan, view);

      let mut write = |text: &str, area: Area, size: f32, bold: bool, tone: u32| {
         let letters = Letters::new(text, area, size * plan.scale, bold);
         letters.map_or(0.0, |letters| {
            letters.lay(&mut canvas, area.moved(shift, 0.0), Tone(tone, 1.0));
            letters.length
         })
      };
      write(&face.title, plan.title, 21.0, true, STARLIGHT);
      write(&face.line, plan.line, 13.0, false, MIST);
      let label = match view.mood {
         LockMood::Lost => LOST_BUTTON,
         LockMood::Busy => BUSY_BUTTON,
         _ => &face.button,
      };
      let is_pale = matches!(view.mood, LockMood::Busy | LockMood::Wait);
      let label_tone = if is_pale { MIST } else { WHITE };
      write(label, plan.button, 14.0, true, label_tone);
      let is_bad = matches!(view.mood, LockMood::Wrong | LockMood::Wait | LockMood::Lost);
      let message = if view.text.is_empty() {
         &face.note
      } else {
         &view.text
      };
      let message_tone = if view.text.is_empty() {
         FAINT
      } else if is_bad {
         RED_TEXT
      } else {
         MIST
      };
      write(
         message,
         plan.message,
         12.0,
         is_bad && !view.text.is_empty(),
         message_tone,
      );
      if view.count == 0 {
         let length = write(&face.hint, plan.field, 15.0, false, FAINT);
         if view.focused && view.caret && takes_keys(view.mood) {
            let x = length.mul_add(-0.5, plan.field.middle().0) - 3.0 * plan.scale;
            caret(&mut canvas, plan, x + shift);
         }
      }
   }

   fn lay_glass(&self, canvas: &mut Canvas<'_>, shift: f32) {
      let card = self.plan.card.moved(shift, 0.0);
      let across = card.wide as usize;
      let round = ROUND_CARD * self.plan.scale;
      canvas.paint(
         card,
         |x, y| from_card(card, round, x, y),
         |x, y| {
            let column = ((x - card.x) as usize).min(across.saturating_sub(1));
            let row = (y - card.y).max(0.0) as usize;
            let pixel = self.glass.get(row * across + column);
            Tone(pixel.copied().unwrap_or(DEEP), 1.0)
         },
      );
      let light = |_: f32, y: f32| {
         let share = (y - card.y) / card.high;
         Tone(WHITE, 0.2).between(Tone(WHITE, 0.07), share)
      };
      let width = self.plan.scale.max(1.0);
      let half = width / 2.0;
      let ring = |x, y| (from_card(card, round, x, y) + half).abs() - half;
      canvas.paint(card, ring, light);
   }
}

const fn takes_keys(mood: LockMood) -> bool {
   matches!(mood, LockMood::Quiet | LockMood::Wrong)
}

fn filled(picture: &RgbImage, wide: u32, high: u32) -> RgbImage {
   let (has_wide, has_high) = picture.dimensions();
   let grow = (wide as f32 / has_wide as f32).max(high as f32 / has_high as f32);
   let part = |side: u32, has: u32| ((side as f32 / grow).round() as u32).clamp(1, has);
   let (take_wide, take_high) = (part(wide, has_wide), part(high, has_high));
   let (x, y) = ((has_wide - take_wide) / 2, (has_high - take_high) / 2);
   let seen = imageops::crop_imm(picture, x, y, take_wide, take_high);
   imageops::resize(&*seen, wide, high, FilterType::Triangle)
}

fn packed(picture: &RgbImage) -> Vec<u32> {
   picture
      .pixels()
      .map(|pixel| u32::from_be_bytes([0, pixel[0], pixel[1], pixel[2]]))
      .collect()
}

fn glass(picture: &RgbImage, card: Area, scale: f32) -> Vec<u32> {
   const SMALLER: u32 = 8;
   let (wide, high) = (card.wide as u32, card.high as u32);
   let reach = |at: f32, most: u32| (at.max(0.0) as u32).min(most.saturating_sub(1));
   let (x, y) = (
      reach(card.x, picture.width()),
      reach(card.y, picture.height()),
   );
   let below = imageops::crop_imm(
      picture,
      x,
      y,
      wide.min(picture.width() - x),
      high.min(picture.height() - y),
   );
   let small = imageops::resize(
      &*below,
      (wide / SMALLER).max(1),
      (high / SMALLER).max(1),
      FilterType::Triangle,
   );
   let soft = imageops::blur(&small, 2.6 * scale.max(1.0));
   let mut pixels = packed(&imageops::resize(&soft, wide, high, FilterType::Triangle));
   let whole = Area::new(0.0, 0.0, card.wide, card.high);
   let mut canvas = Canvas {
      pixels: &mut pixels,
      wide:   wide as usize,
      high:   high as usize,
   };
   let tint =
      |_: f32, y: f32| Tone(0x0014_1640, 0.56).between(Tone(0x000B_0C26, 0.72), y / card.high);
   canvas.paint(whole, |_, _| -1.0, tint);
   pixels
}

fn sheen(area: Area, light: f32, strength: f32) -> impl Fn(f32, f32) -> Tone {
   move |x, y| {
      let share = ((x - area.x) / area.wide).mul_add(0.75, (y - area.y) / area.high * 0.25);
      let tone = Tone(VIOLET, strength).between(Tone(BLUE, strength), share);
      Tone(tone.between(Tone(WHITE, strength), light).0, strength)
   }
}

fn padlock(canvas: &mut Canvas<'_>, icon: Area, scale: f32) {
   canvas.shadow(icon, icon.wide / 2.0, 22.0 * scale, Tone(VIOLET, 0.32));
   canvas.paint(
      icon,
      |x, y| from_card(icon, icon.wide / 2.0, x, y),
      sheen(icon, 0.0, 1.0),
   );
   canvas.edge(icon, icon.wide / 2.0, scale.max(1.0), Tone(WHITE, 0.22));

   let (x, y) = icon.middle();
   let y = 1.0_f32.mul_add(scale, y);
   let body = Area::new(
      11.0_f32.mul_add(-scale, x),
      1.5_f32.mul_add(-scale, y),
      22.0 * scale,
      16.0 * scale,
   );
   let (radius, half) = (6.4 * scale, 1.45 * scale);
   let top = y - 6.2 * scale;
   let shackle = |at_x: f32, at_y: f32| {
      let bow = if at_y <= top {
         ((at_x - x).hypot(at_y - top) - radius).abs()
      } else {
         let side = |side: f32| {
            let foot = (radius.mul_add(side, x), top);
            from_line(foot, (foot.0, y), at_x, at_y)
         };
         side(-1.0).min(side(1.0))
      };
      bow - half
   };
   let hole = body.middle();
   let hole = (hole.0, hole.1 - 1.4 * scale);
   let away = |at_x: f32, at_y: f32| {
      let solid = from_card(body, 3.6 * scale, at_x, at_y);
      let key = (from_card(
         Area::new(hole.0, hole.1, 0.0, 0.0).inside(-2.1 * scale),
         2.1 * scale,
         at_x,
         at_y,
      ))
      .min(from_line(hole, (hole.0, hole.1 + 4.2 * scale), at_x, at_y) - 1.0 * scale);
      solid.max(-key).min(shackle(at_x, at_y))
   };
   canvas.paint(icon, away, |_, _| Tone(STARLIGHT, 1.0));
}

fn field(canvas: &mut Canvas<'_>, plan: &Plan, view: &View, shift: f32) {
   let (area, scale) = (plan.field.moved(shift, 0.0), plan.scale);
   let is_open = takes_keys(view.mood);
   canvas.card(
      area,
      ROUND * scale,
      Tone(0x0003_0410, if is_open { 0.5 } else { 0.32 }),
   );
   let (tone, width) = match view.mood {
      LockMood::Wrong | LockMood::Wait | LockMood::Lost => (Tone(RED, 0.95), 1.4),
      LockMood::Quiet if view.focused => (Tone(LILAC, 0.95), 1.4),
      LockMood::Quiet if view.over == Some(Spot::Field) => (Tone(WHITE, 0.24), 1.0),
      LockMood::Quiet | LockMood::Busy => (Tone(WHITE, 0.14), 1.0),
   };
   canvas.edge(area, ROUND * scale, width * scale, tone);
   if view.count == 0 {
      return;
   }

   let step = DOT_STEP * scale;
   let most = ((area.wide - 28.0 * scale) / step).floor().max(1.0) as usize;
   let shown = view.count.min(most);
   let (middle_x, middle_y) = area.middle();
   let from = ((shown - 1) as f32).mul_add(-step / 2.0, middle_x);
   if view.whole {
      let wide = shown as f32 * step;
      let chosen = Area::new(
         middle_x - wide / 2.0,
         11.0_f32.mul_add(-scale, middle_y),
         wide,
         22.0 * scale,
      );
      canvas.card(chosen, 4.0 * scale, Tone(VIOLET, 0.75));
   }
   let strength = if view.mood == LockMood::Busy {
      0.5
   } else {
      1.0
   };
   for at in 0..shown {
      let dot = Area::new((at as f32).mul_add(step, from), middle_y, 0.0, 0.0);
      canvas.card(
         dot.inside(-DOT * scale),
         DOT * scale,
         Tone(STARLIGHT, strength),
      );
   }
   if view.focused && view.caret && is_open && !view.whole {
      let x = ((shown - 1) as f32).mul_add(step, from) + (DOT + 4.5) * scale;
      caret(canvas, plan, x);
   }
}

fn caret(canvas: &mut Canvas<'_>, plan: &Plan, x: f32) {
   let (_, middle) = plan.field.middle();
   let (width, half) = ((1.5 * plan.scale).round().max(1.0), 9.5 * plan.scale);
   let line = Area::new(
      x.round(),
      (middle - half).round(),
      width,
      (half * 2.0).round(),
   );
   canvas.card(line, 0.0, Tone(LILAC, 1.0));
}

fn button(canvas: &mut Canvas<'_>, plan: &Plan, view: &View, shift: f32) {
   let (area, scale) = (plan.button.moved(shift, 0.0), plan.scale);
   let is_pale = matches!(view.mood, LockMood::Busy | LockMood::Wait);
   let is_over = view.over == Some(Spot::Button) && !is_pale;
   let light = match (is_over, view.down) {
      (true, true) => 0.0,
      (true, false) => 0.13,
      (false, _) => 0.04,
   };
   let strength = if is_pale { 0.45 } else { 1.0 };
   canvas.paint(
      area,
      |x, y| from_card(area, ROUND * scale, x, y),
      sheen(area, light, strength),
   );
   canvas.edge(
      area,
      ROUND * scale,
      scale.max(1.0),
      Tone(WHITE, 0.14 * strength),
   );
}

fn windows(canvas: &mut Canvas<'_>, plan: &Plan, view: &View) {
   let scale = plan.scale;
   for &(spot, area) in &plan.windows {
      let is_over = view.over == Some(spot);
      if is_over {
         let tone = if spot == Spot::Close {
            Tone(0x00E8_1123, if view.down { 0.8 } else { 1.0 })
         } else {
            Tone(WHITE, if view.down { 0.07 } else { 0.12 })
         };
         canvas.card(area, 0.0, tone);
      }
      let tone = Tone(if is_over { WHITE } else { MIST }, 1.0);
      let (x, y) = area.middle();
      let (x, y) = (x.floor() + 0.5, y.floor() + 0.5);
      let half = (5.0 * scale).round();
      let width = scale.max(1.0);
      let square = |x: f32, y: f32, half: f32| Area::new(x, y, 0.0, 0.0).inside(-half - 0.5);
      match spot {
         Spot::Shrink => canvas.line((x - half, y), (x + half, y), width, tone),
         Spot::Grow if view.zoomed => {
            let away = scale.round();
            let small = half - away;
            canvas.edge(square(x - away, y + away, small), scale, width, tone);
            let (left, right) = (x - small + away, x + half);
            let (top, bottom) = (y - half, y + small - away);
            canvas.line((left, top), (right, top), width, tone);
            canvas.line((right, top), (right, bottom), width, tone);
         },
         Spot::Grow => canvas.edge(square(x, y, half), 1.5 * scale, width, tone),
         Spot::Close => {
            canvas.line((x - half, y - half), (x + half, y + half), width, tone);
            canvas.line((x - half, y + half), (x + half, y - half), width, tone);
         },
         Spot::Field | Spot::Button => {},
      }
   }
}

struct Letters {
   cover:  Vec<f32>,
   wide:   usize,
   length: f32,
}

impl Letters {
   const FINER: i32 = 4;

   fn new(text: &str, area: Area, size: f32, bold: bool) -> Option<Self> {
      let units = text.encode_utf16().collect::<Vec<_>>();
      let count = i32::try_from(units.len()).ok().filter(|count| *count > 0)?;
      let name = "Segoe UI\0".encode_utf16().collect::<Vec<_>>();
      let [wide, high] = [area.wide, area.high].map(|side| side as i32);
      let mut sheet = Sheet::new([wide * Self::FINER, high * Self::FINER])?;
      let mut place = RECT {
         left:   0,
         top:    0,
         right:  wide * Self::FINER,
         bottom: high * Self::FINER,
      };
      let mut taken = SIZE { cx: 0, cy: 0 };
      unsafe {
         let font = CreateFontW(
            -((size * Self::FINER as f32).round() as i32),
            0,
            0,
            0,
            if bold { 600 } else { 400 },
            0,
            0,
            0,
            u32::from(DEFAULT_CHARSET),
            u32::from(OUT_DEFAULT_PRECIS),
            u32::from(CLIP_DEFAULT_PRECIS),
            u32::from(ANTIALIASED_QUALITY),
            0,
            name.as_ptr(),
         );
         let before = SelectObject(sheet.dc, font);
         SetTextColor(sheet.dc, WHITE);
         GetTextExtentPoint32W(sheet.dc, units.as_ptr(), count, &raw mut taken);
         DrawTextW(
            sheet.dc,
            units.as_ptr(),
            count,
            &raw mut place,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
         );
         SelectObject(sheet.dc, before);
         DeleteObject(font);
      }
      let finer = Self::FINER as usize;
      let drawn = sheet.canvas();
      let mut cover = vec![0.0; wide as usize * high as usize];
      for (y, row) in drawn.pixels.chunks_exact(drawn.wide).enumerate() {
         for (x, pixel) in row.iter().enumerate() {
            cover[y / finer * wide as usize + x / finer] += (pixel & 0xFF) as f32;
         }
      }
      let whole = 255.0 * (finer * finer) as f32;
      cover.iter_mut().for_each(|light| *light /= whole);
      Some(Self {
         cover,
         wide: wide as usize,
         length: taken.cx as f32 / Self::FINER as f32,
      })
   }

   fn lay(&self, canvas: &mut Canvas<'_>, area: Area, tone: Tone) {
      canvas.paint(
         area,
         |x, y| from_card(area, 0.0, x, y),
         |x, y| {
            let (column, row) = ((x - area.x) as usize, (y - area.y) as usize);
            let light = self.cover.get(row * self.wide + column);
            Tone(tone.0, tone.1 * light.copied().unwrap_or(0.0))
         },
      );
   }
}

pub fn shaken(after_ms: u128) -> Option<f32> {
   const STEPS: [f32; 11] = [0.0, -2.0, 4.0, -7.0, 7.0, -7.0, 7.0, -7.0, 4.0, -2.0, 0.0];
   const WHOLE_MS: f32 = 320.0;
   let at = after_ms as f32 / WHOLE_MS * 10.0;
   if at >= 10.0 {
      return None;
   }
   let step = at as usize;
   Some((STEPS[step + 1] - STEPS[step]).mul_add(at.fract(), STEPS[step]))
}

#[cfg(test)]
mod tests {
   use std::{
      env,
      path::Path,
   };

   use super::*;

   fn face() -> LockFace {
      LockFace {
         title:   "Discord locked".to_owned(),
         line:    "Enter your PIN to unlock.".to_owned(),
         hint:    "Enter PIN".to_owned(),
         button:  "Unlock".to_owned(),
         note:    "Stays locked even if Discord is restarted.".to_owned(),
         picture: None,
      }
   }

   fn view(mood: LockMood, count: usize, text: &str) -> View {
      View {
         count,
         whole: false,
         text: text.to_owned(),
         mood,
         focused: true,
         caret: true,
         over: None,
         down: false,
         shift: 0.0,
         zoomed: false,
      }
   }

   fn save(sheet: &mut Sheet, name: &str) {
      let Some(folder) = env::var_os("VELACORD_PICTURES") else {
         return;
      };
      let canvas = sheet.canvas();
      let bytes = canvas.pixels.iter().flat_map(|pixel| {
         let [_, red, green, blue] = pixel.to_be_bytes();
         [red, green, blue]
      });
      let picture = RgbImage::from_raw(canvas.wide as u32, canvas.high as u32, bytes.collect());
      let path = Path::new(&folder).join(format!("{name}.png"));
      picture.unwrap().save(path).unwrap();
   }

   #[test]
   fn everything_has_its_place_in_every_window() {
      for scale in [1.0, 1.25, 1.5, 2.0] {
         for size in [[1650, 939], [940, 500], [800, 420], [400, 700], [300, 340]] {
            let pixels = size.map(|side| (side as f32 * scale) as i32);
            let plan = Plan::new(pixels, scale);
            let mut rows = vec![plan.title, plan.line, plan.field, plan.button, plan.message];
            rows.extend(plan.icon);
            for (at, one) in rows.iter().enumerate() {
               let card = plan.card;
               assert!(one.x >= card.x && one.x + one.wide <= card.x + card.wide);
               assert!(one.y >= card.y && one.y + one.high <= card.y + card.high);
               for other in &rows[at + 1..] {
                  assert!(one.y + one.high <= other.y || other.y + other.high <= one.y);
               }
            }
            assert!(plan.card.x >= 0.0, "{size:?} {scale}");
            assert_eq!(plan.icon.is_none(), size[1] < 460);
            let (x, y) = plan.button.middle();
            assert_eq!(plan.at(x, y), Some(Spot::Button));
            assert_eq!(plan.at(pixels[0] as f32 - 4.0, 4.0), Some(Spot::Close));
            assert_eq!(plan.at(2.0, 2.0), None);
         }
      }
   }

   #[test]
   fn the_card_shakes_and_comes_to_rest() {
      assert_eq!(shaken(0), Some(0.0));
      assert_eq!(shaken(96), Some(-7.0));
      assert!(shaken(319).is_some());
      assert_eq!(shaken(320), None);
   }

   #[test]
   fn a_picture_fills_the_window_without_being_squeezed() {
      let mut picture = RgbImage::from_pixel(400, 100, image::Rgb([0, 0, 0]));
      for y in 0..100 {
         for x in 150..250 {
            picture.put_pixel(x, y, image::Rgb([255, 255, 255]));
         }
      }
      let seen = filled(&picture, 200, 200);
      assert_eq!(seen.dimensions(), (200, 200));
      assert!(
         [2, 100, 197]
            .iter()
            .all(|x| seen.get_pixel(*x, 100)[0] > 250)
      );
   }

   #[test]
   fn every_state_can_be_drawn() {
      let face = face();
      let picture = imageops::thumbnail(&picture_of(&face), 1280, 762);
      let mut pressed = view(LockMood::Quiet, 6, "");
      (pressed.over, pressed.whole) = (Some(Spot::Button), true);
      let mut away = view(LockMood::Quiet, 0, "");
      (away.focused, away.over, away.zoomed) = (false, Some(Spot::Close), true);
      let mut shaking = view(LockMood::Wrong, 0, "Wrong PIN");
      shaking.shift = 7.0;
      let views = [
         ("quiet", view(LockMood::Quiet, 0, "")),
         ("typed", view(LockMood::Quiet, 6, "")),
         ("chosen", pressed),
         ("away", away),
         ("many", view(LockMood::Quiet, 60, "")),
         ("busy", view(LockMood::Busy, 0, "")),
         ("wrong", shaking),
         (
            "wait",
            view(LockMood::Wait, 0, "Too many attempts. Wait 5s."),
         ),
         (
            "lost",
            view(
               LockMood::Lost,
               0,
               "The lock stopped. Restart Discord to unlock.",
            ),
         ),
      ];
      for (size, scale) in [([1100, 620], 1.0), ([1100, 720], 1.5), ([700, 420], 1.0)] {
         let backdrop = Backdrop::new(&picture, false, size, scale);
         let mut sheet = Sheet::new(size).unwrap();
         let mut seen = Vec::new();
         for (name, view) in &views {
            backdrop.draw(&mut sheet, &face, view);
            save(&mut sheet, &format!("lock-{name}-{}-{scale}", size[1]));
            let pixels = sheet.canvas().pixels.to_vec();
            assert!(!seen.contains(&pixels), "{name} looks like another one");
            seen.push(pixels);
         }
      }
   }
}
