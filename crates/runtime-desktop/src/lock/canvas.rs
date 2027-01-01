#![expect(
   clippy::cast_possible_truncation,
   clippy::cast_precision_loss,
   clippy::cast_sign_loss,
   reason = "pixels of a window stay far below 2^24"
)]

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

   pub fn moved(self, x: f32, y: f32) -> Self {
      Self {
         x: self.x + x,
         y: self.y + y,
         ..self
      }
   }

   pub const fn middle(&self) -> (f32, f32) {
      (self.x + self.wide / 2.0, self.y + self.high / 2.0)
   }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tone(pub u32, pub f32);

impl Tone {
   pub fn between(self, other: Self, share: f32) -> Self {
      let share = share.clamp(0.0, 1.0);
      let part = |shift: u32| {
         let [from, to] = [self.0, other.0].map(|color| (color >> shift & 0xFF) as f32);
         ((to - from).mul_add(share, from).round() as u32) << shift
      };
      Self(
         part(16) | part(8) | part(0),
         (other.1 - self.1).mul_add(share, self.1),
      )
   }

   fn over(self, under: u32, cover: f32) -> u32 {
      let light = (self.1 * cover).clamp(0.0, 1.0);
      let share = (light * 256.0).round() as u32;
      let part = |shift: u32| {
         let (top, below) = (self.0 >> shift & 0xFF, under >> shift & 0xFF);
         ((top * share + below * (256 - share) + 128) >> 8) << shift
      };
      part(16) | part(8) | part(0)
   }
}

pub struct Canvas<'pixels> {
   pub pixels: &'pixels mut [u32],
   pub wide:   usize,
   pub high:   usize,
}

impl Canvas<'_> {
   pub fn paint(
      &mut self,
      reach: Area,
      away: impl Fn(f32, f32) -> f32,
      tone: impl Fn(f32, f32) -> Tone,
   ) {
      let across = |at: f32| (at.max(0.0) as usize).min(self.wide);
      let down = |at: f32| (at.max(0.0) as usize).min(self.high);
      let (left, right) = (
         across(reach.x.floor() - 1.0),
         across((reach.x + reach.wide).ceil() + 1.0),
      );
      let (top, bottom) = (
         down(reach.y.floor() - 1.0),
         down((reach.y + reach.high).ceil() + 1.0),
      );
      for y in top..bottom {
         let row = &mut self.pixels[y * self.wide..][left..right.max(left)];
         let at_y = y as f32 + 0.5;
         for (pixel, x) in row.iter_mut().zip(left..) {
            let at_x = x as f32 + 0.5;
            let cover = (0.5 - away(at_x, at_y)).clamp(0.0, 1.0);
            if cover > 0.0 {
               *pixel = tone(at_x, at_y).over(*pixel, cover);
            }
         }
      }
   }

   pub fn card(&mut self, area: Area, round: f32, tone: Tone) {
      self.paint(area, |x, y| from_card(area, round, x, y), |_, _| tone);
   }

   pub fn edge(&mut self, area: Area, round: f32, width: f32, tone: Tone) {
      let half = width / 2.0;
      let ring = |x, y| (from_card(area, round, x, y) + half).abs() - half;
      self.paint(area, ring, |_, _| tone);
   }

   pub fn shadow(&mut self, area: Area, round: f32, reach: f32, tone: Tone) {
      let soft = |x, y| {
         let near = (1.0 - from_card(area, round, x, y) / reach).clamp(0.0, 1.0);
         Tone(tone.0, tone.1 * near * near)
      };
      self.paint(area.inside(-reach), |_, _| 0.0, soft);
   }

   pub fn line(&mut self, from: (f32, f32), to: (f32, f32), width: f32, tone: Tone) {
      let reach = Area::new(
         from.0.min(to.0),
         from.1.min(to.1),
         (from.0 - to.0).abs(),
         (from.1 - to.1).abs(),
      );
      let away = |x, y| from_line(from, to, x, y) - width / 2.0;
      self.paint(reach.inside(-width), away, |_, _| tone);
   }
}

pub fn from_card(area: Area, round: f32, x: f32, y: f32) -> f32 {
   let (middle_x, middle_y) = area.middle();
   let round = round.min(area.wide / 2.0).min(area.high / 2.0);
   let over_x = (x - middle_x).abs() - area.wide / 2.0 + round;
   let over_y = (y - middle_y).abs() - area.high / 2.0 + round;
   over_x.max(0.0).hypot(over_y.max(0.0)) + over_x.max(over_y).min(0.0) - round
}

pub fn from_line(from: (f32, f32), to: (f32, f32), x: f32, y: f32) -> f32 {
   let (along_x, along_y) = (to.0 - from.0, to.1 - from.1);
   let whole = along_x.mul_add(along_x, along_y * along_y);
   let share = if whole > 0.0 {
      ((x - from.0).mul_add(along_x, (y - from.1) * along_y) / whole).clamp(0.0, 1.0)
   } else {
      0.0
   };
   along_x
      .mul_add(-share, x - from.0)
      .hypot(along_y.mul_add(-share, y - from.1))
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn a_card_covers_its_area_and_has_round_corners() {
      let mut pixels = vec![0_u32; 40 * 30];
      let mut canvas = Canvas {
         pixels: &mut pixels,
         wide:   40,
         high:   30,
      };
      canvas.card(
         Area::new(10.0, 5.0, 20.0, 20.0),
         6.0,
         Tone(0x00FF_FFFF, 1.0),
      );
      let at = |x: usize, y: usize| pixels[y * 40 + x];
      assert_eq!(at(20, 15), 0x00FF_FFFF);
      assert_eq!([at(9, 15), at(30, 15), at(10, 5), at(29, 24)], [0; 4]);
      assert_eq!(
         [at(10, 15), at(29, 15), at(20, 5), at(20, 24)],
         [0x00FF_FFFF; 4]
      );
   }

   #[test]
   fn nothing_is_painted_outside_the_picture() {
      let mut pixels = vec![7_u32; 8 * 4];
      let mut canvas = Canvas {
         pixels: &mut pixels,
         wide:   8,
         high:   4,
      };
      canvas.card(Area::new(-50.0, -50.0, 20.0, 20.0), 2.0, Tone(0, 1.0));
      canvas.card(Area::new(50.0, 50.0, 20.0, 20.0), 2.0, Tone(0, 1.0));
      canvas.line((-20.0, 2.0), (-9.0, 2.0), 3.0, Tone(0, 1.0));
      assert!(pixels.iter().all(|pixel| *pixel == 7));
   }

   #[test]
   fn a_tone_mixes_with_what_lies_below() {
      assert_eq!(Tone(0x00FF_0000, 1.0).over(0x0000_00FF, 1.0), 0x00FF_0000);
      assert_eq!(Tone(0x00FF_0000, 0.0).over(0x0000_00FF, 1.0), 0x0000_00FF);
      assert_eq!(Tone(0x00C8_0000, 0.5).over(0x0000_00C8, 1.0), 0x0064_0064);
      let middle = Tone(0x0000_0000, 0.0).between(Tone(0x0064_C832, 1.0), 0.5);
      assert_eq!(middle, Tone(0x0032_6419, 0.5));
   }
}
