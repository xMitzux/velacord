#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hsl {
   pub hue:        f32,
   pub saturation: f32,
   pub lightness:  f32,
}

fn channels(color: u32) -> [f32; 3] {
   let [_, red, green, blue] = color.to_be_bytes();
   [red, green, blue].map(|channel| f32::from(channel) / 255.0)
}

#[expect(
   clippy::cast_possible_truncation,
   clippy::cast_sign_loss,
   reason = "clamped to one byte"
)]
fn byte(channel: f32) -> u8 {
   (channel.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn packed([red, green, blue]: [f32; 3]) -> u32 {
   u32::from_be_bytes([0, byte(red), byte(green), byte(blue)])
}

pub fn parse(text: &str) -> Option<u32> {
   let digits = text.trim().trim_start_matches('#');
   if digits.len() != 6 || !digits.bytes().all(|digit| digit.is_ascii_hexdigit()) {
      return None;
   }
   u32::from_str_radix(digits, 16).ok()
}

pub fn hex(color: u32) -> String {
   format!("#{color:06x}")
}

pub fn to_hsl(color: u32) -> Hsl {
   let [red, green, blue] = channels(color);
   let most = red.max(green).max(blue);
   let least = red.min(green).min(blue);
   let spread = most - least;
   let lightness = f32::midpoint(most, least);
   if spread < 0.0001 {
      return Hsl {
         hue:        0.0,
         saturation: 0.0,
         lightness:  lightness * 100.0,
      };
   }
   let saturation = spread / (1.0 - (2.0 * lightness - 1.0).abs());
   let sector = if most <= red {
      ((green - blue) / spread).rem_euclid(6.0)
   } else if most <= green {
      (blue - red) / spread + 2.0
   } else {
      (red - green) / spread + 4.0
   };
   Hsl {
      hue:        sector * 60.0,
      saturation: saturation * 100.0,
      lightness:  lightness * 100.0,
   }
}

pub fn from_hsl(color: Hsl) -> u32 {
   let saturation = color.saturation.clamp(0.0, 100.0) / 100.0;
   let lightness = color.lightness.clamp(0.0, 100.0) / 100.0;
   let chroma = (1.0 - (2.0 * lightness - 1.0).abs()) * saturation;
   let sector = color.hue.rem_euclid(360.0) / 60.0;
   let second = chroma * (1.0 - (sector.rem_euclid(2.0) - 1.0).abs());
   let base = lightness - chroma / 2.0;
   let mixed = if sector < 1.0 {
      [chroma, second, 0.0]
   } else if sector < 2.0 {
      [second, chroma, 0.0]
   } else if sector < 3.0 {
      [0.0, chroma, second]
   } else if sector < 4.0 {
      [0.0, second, chroma]
   } else if sector < 5.0 {
      [second, 0.0, chroma]
   } else {
      [chroma, 0.0, second]
   };
   packed(mixed.map(|channel| channel + base))
}

pub fn mix(from: u32, to: u32, share: f32) -> u32 {
   let [from, to] = [channels(from), channels(to)];
   packed(std::array::from_fn(|index| {
      from[index] + (to[index] - from[index]) * share
   }))
}

fn luminance(color: u32) -> f32 {
   let [red, green, blue] = channels(color).map(|channel| {
      if channel <= 0.040_45 {
         channel / 12.92
      } else {
         ((channel + 0.055) / 1.055).powf(2.4)
      }
   });
   0.2126 * red + 0.7152 * green + 0.0722 * blue
}

pub fn contrast(one: u32, other: u32) -> f32 {
   let [one, other] = [luminance(one), luminance(other)];
   (one.max(other) + 0.05) / (one.min(other) + 0.05)
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn colors_survive_the_way_to_the_sliders_and_back() {
      for color in [
         0x00_0000, 0xFF_FFFF, 0x8B_5CF6, 0xE1_1D2E, 0x12_3456, 0x00_FF7F,
      ] {
         let back = from_hsl(to_hsl(color));
         let [_, red, green, blue] = color.to_be_bytes();
         let [_, red_back, green_back, blue_back] = back.to_be_bytes();
         for (before, after) in [(red, red_back), (green, green_back), (blue, blue_back)] {
            assert!(
               before.abs_diff(after) <= 1,
               "{} became {}",
               hex(color),
               hex(back)
            );
         }
      }
   }

   #[test]
   fn only_six_digit_colors_are_read() {
      assert_eq!(parse(" #8B5cf6 "), Some(0x8B_5CF6));
      assert_eq!(parse("8b5cf6"), Some(0x8B_5CF6));
      for wrong in ["", "#fff", "#12345g", "+12345", "red"] {
         assert_eq!(parse(wrong), None, "{wrong}");
      }
   }

   #[test]
   fn black_on_white_has_the_highest_contrast() {
      assert!((contrast(0, 0xFF_FFFF) - 21.0).abs() < 0.1);
      assert!((contrast(0x77_7777, 0x77_7777) - 1.0).abs() < 0.01);
   }
}
