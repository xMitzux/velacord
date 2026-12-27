use std::f32::consts::TAU;

const NAMED: [(&str, u32); 148] = [
   ("aliceblue", 0xF0_F8FF),
   ("antiquewhite", 0xFA_EBD7),
   ("aqua", 0x00_FFFF),
   ("aquamarine", 0x7F_FFD4),
   ("azure", 0xF0_FFFF),
   ("beige", 0xF5_F5DC),
   ("bisque", 0xFF_E4C4),
   ("black", 0x00_0000),
   ("blanchedalmond", 0xFF_EBCD),
   ("blue", 0x00_00FF),
   ("blueviolet", 0x8A_2BE2),
   ("brown", 0xA5_2A2A),
   ("burlywood", 0xDE_B887),
   ("cadetblue", 0x5F_9EA0),
   ("chartreuse", 0x7F_FF00),
   ("chocolate", 0xD2_691E),
   ("coral", 0xFF_7F50),
   ("cornflowerblue", 0x64_95ED),
   ("cornsilk", 0xFF_F8DC),
   ("crimson", 0xDC_143C),
   ("cyan", 0x00_FFFF),
   ("darkblue", 0x00_008B),
   ("darkcyan", 0x00_8B8B),
   ("darkgoldenrod", 0xB8_860B),
   ("darkgray", 0xA9_A9A9),
   ("darkgreen", 0x00_6400),
   ("darkgrey", 0xA9_A9A9),
   ("darkkhaki", 0xBD_B76B),
   ("darkmagenta", 0x8B_008B),
   ("darkolivegreen", 0x55_6B2F),
   ("darkorange", 0xFF_8C00),
   ("darkorchid", 0x99_32CC),
   ("darkred", 0x8B_0000),
   ("darksalmon", 0xE9_967A),
   ("darkseagreen", 0x8F_BC8F),
   ("darkslateblue", 0x48_3D8B),
   ("darkslategray", 0x2F_4F4F),
   ("darkslategrey", 0x2F_4F4F),
   ("darkturquoise", 0x00_CED1),
   ("darkviolet", 0x94_00D3),
   ("deeppink", 0xFF_1493),
   ("deepskyblue", 0x00_BFFF),
   ("dimgray", 0x69_6969),
   ("dimgrey", 0x69_6969),
   ("dodgerblue", 0x1E_90FF),
   ("firebrick", 0xB2_2222),
   ("floralwhite", 0xFF_FAF0),
   ("forestgreen", 0x22_8B22),
   ("fuchsia", 0xFF_00FF),
   ("gainsboro", 0xDC_DCDC),
   ("ghostwhite", 0xF8_F8FF),
   ("gold", 0xFF_D700),
   ("goldenrod", 0xDA_A520),
   ("gray", 0x80_8080),
   ("green", 0x00_8000),
   ("greenyellow", 0xAD_FF2F),
   ("grey", 0x80_8080),
   ("honeydew", 0xF0_FFF0),
   ("hotpink", 0xFF_69B4),
   ("indianred", 0xCD_5C5C),
   ("indigo", 0x4B_0082),
   ("ivory", 0xFF_FFF0),
   ("khaki", 0xF0_E68C),
   ("lavender", 0xE6_E6FA),
   ("lavenderblush", 0xFF_F0F5),
   ("lawngreen", 0x7C_FC00),
   ("lemonchiffon", 0xFF_FACD),
   ("lightblue", 0xAD_D8E6),
   ("lightcoral", 0xF0_8080),
   ("lightcyan", 0xE0_FFFF),
   ("lightgoldenrodyellow", 0xFA_FAD2),
   ("lightgray", 0xD3_D3D3),
   ("lightgreen", 0x90_EE90),
   ("lightgrey", 0xD3_D3D3),
   ("lightpink", 0xFF_B6C1),
   ("lightsalmon", 0xFF_A07A),
   ("lightseagreen", 0x20_B2AA),
   ("lightskyblue", 0x87_CEFA),
   ("lightslategray", 0x77_8899),
   ("lightslategrey", 0x77_8899),
   ("lightsteelblue", 0xB0_C4DE),
   ("lightyellow", 0xFF_FFE0),
   ("lime", 0x00_FF00),
   ("limegreen", 0x32_CD32),
   ("linen", 0xFA_F0E6),
   ("magenta", 0xFF_00FF),
   ("maroon", 0x80_0000),
   ("mediumaquamarine", 0x66_CDAA),
   ("mediumblue", 0x00_00CD),
   ("mediumorchid", 0xBA_55D3),
   ("mediumpurple", 0x93_70DB),
   ("mediumseagreen", 0x3C_B371),
   ("mediumslateblue", 0x7B_68EE),
   ("mediumspringgreen", 0x00_FA9A),
   ("mediumturquoise", 0x48_D1CC),
   ("mediumvioletred", 0xC7_1585),
   ("midnightblue", 0x19_1970),
   ("mintcream", 0xF5_FFFA),
   ("mistyrose", 0xFF_E4E1),
   ("moccasin", 0xFF_E4B5),
   ("navajowhite", 0xFF_DEAD),
   ("navy", 0x00_0080),
   ("oldlace", 0xFD_F5E6),
   ("olive", 0x80_8000),
   ("olivedrab", 0x6B_8E23),
   ("orange", 0xFF_A500),
   ("orangered", 0xFF_4500),
   ("orchid", 0xDA_70D6),
   ("palegoldenrod", 0xEE_E8AA),
   ("palegreen", 0x98_FB98),
   ("paleturquoise", 0xAF_EEEE),
   ("palevioletred", 0xDB_7093),
   ("papayawhip", 0xFF_EFD5),
   ("peachpuff", 0xFF_DAB9),
   ("peru", 0xCD_853F),
   ("pink", 0xFF_C0CB),
   ("plum", 0xDD_A0DD),
   ("powderblue", 0xB0_E0E6),
   ("purple", 0x80_0080),
   ("rebeccapurple", 0x66_3399),
   ("red", 0xFF_0000),
   ("rosybrown", 0xBC_8F8F),
   ("royalblue", 0x41_69E1),
   ("saddlebrown", 0x8B_4513),
   ("salmon", 0xFA_8072),
   ("sandybrown", 0xF4_A460),
   ("seagreen", 0x2E_8B57),
   ("seashell", 0xFF_F5EE),
   ("sienna", 0xA0_522D),
   ("silver", 0xC0_C0C0),
   ("skyblue", 0x87_CEEB),
   ("slateblue", 0x6A_5ACD),
   ("slategray", 0x70_8090),
   ("slategrey", 0x70_8090),
   ("snow", 0xFF_FAFA),
   ("springgreen", 0x00_FF7F),
   ("steelblue", 0x46_82B4),
   ("tan", 0xD2_B48C),
   ("teal", 0x00_8080),
   ("thistle", 0xD8_BFD8),
   ("tomato", 0xFF_6347),
   ("turquoise", 0x40_E0D0),
   ("violet", 0xEE_82EE),
   ("wheat", 0xF5_DEB3),
   ("white", 0xFF_FFFF),
   ("whitesmoke", 0xF5_F5F5),
   ("yellow", 0xFF_FF00),
   ("yellowgreen", 0x9A_CD32),
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Color {
   pub r: u8,
   pub g: u8,
   pub b: u8,
   pub a: u8,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Hsla {
   pub h: f32,
   pub s: f32,
   pub l: f32,
   pub a: f32,
}

fn share(channel: u8) -> f32 {
   f32::from(channel) / 255.0
}

#[expect(
   clippy::cast_possible_truncation,
   clippy::cast_sign_loss,
   reason = "a rounded share of 255 fits"
)]
fn channel(share: f32) -> u8 {
   (share.clamp(0.0, 1.0) * 255.0).round() as u8
}

impl Color {
   pub const INK: Self = Self::rgb(17, 18, 20);
   pub const WHITE: Self = Self::rgb(255, 255, 255);

   #[must_use]
   pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
      Self::rgba(r, g, b, u8::MAX)
   }

   #[must_use]
   pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
      Self { r, g, b, a }
   }

   #[must_use]
   pub const fn from_rgba_u32(word: u32) -> Self {
      let [r, g, b, a] = word.to_be_bytes();
      Self { r, g, b, a }
   }

   #[must_use]
   pub const fn to_rgba_u32(self) -> u32 {
      u32::from_be_bytes([self.r, self.g, self.b, self.a])
   }

   #[must_use]
   pub const fn to_argb_u32(self) -> u32 {
      self.to_rgba_u32().rotate_right(u8::BITS)
   }

   #[must_use]
   pub fn to_hex(self) -> String {
      let word = self.to_rgba_u32();
      if self.a == u8::MAX {
         format!("#{:06x}", word >> u8::BITS)
      } else {
         format!("#{word:08x}")
      }
   }

   #[must_use]
   pub const fn with_alpha(self, a: u8) -> Self {
      Self { a, ..self }
   }

   #[must_use]
   pub fn to_hsla(self) -> Hsla {
      let [r, g, b, a] = [self.r, self.g, self.b, self.a].map(share);
      let (most, least) = (r.max(g).max(b), r.min(g).min(b));
      let (l, spread) = (f32::midpoint(most, least), most - least);
      if self.r == self.g && self.g == self.b {
         return Hsla {
            h: 0.0,
            s: 0.0,
            l,
            a,
         };
      }
      let sixths = if r >= most {
         (g - b) / spread + if g < b { 6.0 } else { 0.0 }
      } else if g >= most {
         (b - r) / spread + 2.0
      } else {
         (r - g) / spread + 4.0
      };
      let reach = if l > 0.5 {
         2.0 - most - least
      } else {
         most + least
      };
      Hsla {
         h: (sixths / 6.0).rem_euclid(1.0),
         s: spread / reach,
         l,
         a,
      }
   }

   #[must_use]
   pub fn from_hsla(Hsla { h, s, l, a }: Hsla) -> Self {
      let top = if l < 0.5 {
         l * (1.0 + s)
      } else {
         l.mul_add(-s, l + s)
      };
      let bottom = 2.0_f32.mul_add(l, -top);
      let at = |turn: f32| {
         let turn = turn.rem_euclid(1.0);
         let rise = if turn < 1.0 / 6.0 {
            6.0 * turn
         } else if turn < 0.5 {
            1.0
         } else if turn < 2.0 / 3.0 {
            (2.0 / 3.0 - turn) * 6.0
         } else {
            0.0
         };
         channel((top - bottom).mul_add(rise, bottom))
      };
      Self::rgba(at(h + 1.0 / 3.0), at(h), at(h - 1.0 / 3.0), channel(a))
   }

   #[must_use]
   pub fn shift_lightness(self, by: f32) -> Self {
      let hsla = self.to_hsla();
      Self::from_hsla(Hsla {
         l: (hsla.l + by).clamp(0.0, 1.0),
         ..hsla
      })
   }

   #[must_use]
   pub fn mix(self, other: Self, amount: f32) -> Self {
      let amount = amount.clamp(0.0, 1.0);
      let between = |from: u8, to: u8| {
         let (from, to) = (f32::from(from), f32::from(to));
         channel((to - from).mul_add(amount, from) / 255.0)
      };
      Self::rgba(
         between(self.r, other.r),
         between(self.g, other.g),
         between(self.b, other.b),
         between(self.a, other.a),
      )
   }

   #[must_use]
   pub fn relative_luminance(self) -> f32 {
      [(self.r, 0.2126), (self.g, 0.7152), (self.b, 0.0722)]
         .into_iter()
         .map(|(value, weight)| {
            let value = share(value);
            weight
               * if value <= 0.03928 {
                  value / 12.92
               } else {
                  ((value + 0.055) / 1.055).powf(2.4)
               }
         })
         .sum()
   }

   #[must_use]
   pub fn readable_foreground(self) -> Self {
      let own = self.relative_luminance() + 0.05;
      let white = (Self::WHITE.relative_luminance() + 0.05) / own;
      let ink = Self::INK.relative_luminance() + 0.05;
      if white >= own.max(ink) / own.min(ink) {
         Self::WHITE
      } else {
         Self::INK
      }
   }

   #[must_use]
   pub fn from_css(text: &str) -> Option<Self> {
      let text = text.trim().to_ascii_lowercase();
      if let Some(digits) = text.strip_prefix('#') {
         return Self::from_digits(digits);
      }
      if text == "transparent" {
         return Some(Self::default());
      }
      if let Ok(at) = NAMED.binary_search_by_key(&text.as_str(), |(name, _)| name) {
         return Some(Self::from_rgba_u32(NAMED[at].1 << u8::BITS | 0xFF));
      }
      let (function, rest) = text.split_once('(')?;
      let (list, _) = rest.rsplit_once(')')?;
      let numbers = list
         .split(|c: char| c.is_ascii_whitespace() || matches!(c, ',' | '/'))
         .filter(|word| !word.is_empty())
         .map(number)
         .collect::<Option<Vec<_>>>()?;
      let (&[first, second, third], alpha) = numbers.split_first_chunk()?;
      let a = match alpha {
         [] => 1.0,
         [(value, "%")] => value / 100.0,
         [(value, _)] => *value,
         _ => return None,
      };
      match function {
         "rgb" | "rgba" => {
            let [r, g, b] = [first, second, third]
               .map(|(value, unit)| channel(value / if unit == "%" { 100.0 } else { 255.0 }));
            Some(Self::rgba(r, g, b, channel(a)))
         },
         "hsl" | "hsla" => {
            let turn = match first.1 {
               "" | "deg" => 360.0,
               "grad" => 400.0,
               "rad" => TAU,
               "turn" => 1.0,
               _ => return None,
            };
            let [s, l] = [second, third].map(|(value, _)| (value / 100.0).clamp(0.0, 1.0));
            Some(Self::from_hsla(Hsla {
               h: (first.0 / turn).rem_euclid(1.0),
               s,
               l,
               a,
            }))
         },
         _ => None,
      }
   }

   fn from_digits(digits: &str) -> Option<Self> {
      let word = hex(digits)?;
      let doubled = |shift: u32| (word >> shift & 0xF) as u8 * 0x11;
      match digits.len() {
         3 => Some(Self::rgb(doubled(8), doubled(4), doubled(0))),
         4 => Some(Self::rgba(doubled(12), doubled(8), doubled(4), doubled(0))),
         6 => Some(Self::from_rgba_u32(word << u8::BITS | 0xFF)),
         8 => Some(Self::from_rgba_u32(word)),
         _ => None,
      }
   }
}

fn hex(digits: &str) -> Option<u32> {
   let plain = digits.bytes().all(|digit| digit.is_ascii_hexdigit());
   u32::from_str_radix(digits, 16).ok().filter(|_| plain)
}

pub(crate) fn number(word: &str) -> Option<(f32, &str)> {
   let signed = word.strip_prefix(['+', '-']).unwrap_or(word);
   let unit = signed.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.');
   let (value, unit) = word.split_at(word.len() - unit.len());
   value
      .parse()
      .ok()
      .filter(|value: &f32| value.is_finite())
      .map(|value| (value, unit))
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn reads_every_way_to_write_a_color() {
      for (text, expected) in [
         ("#f0a", Color::rgb(0xFF, 0x00, 0xAA)),
         ("#F0A8", Color::rgba(0xFF, 0x00, 0xAA, 0x88)),
         (" #1e1e2e ", Color::rgb(0x1E, 0x1E, 0x2E)),
         ("#1e1e2e40", Color::rgba(0x1E, 0x1E, 0x2E, 0x40)),
         ("RebeccaPurple", Color::rgb(0x66, 0x33, 0x99)),
         ("hotpink", Color::rgb(0xFF, 0x69, 0xB4)),
         ("transparent", Color::rgba(0, 0, 0, 0)),
         ("rgb(30 30 46 / 50%)", Color::rgba(30, 30, 46, 128)),
         ("rgba(122, 162, 247, 0.5)", Color::rgba(122, 162, 247, 128)),
         ("rgb(100%, 0%, 300%)", Color::rgb(255, 0, 255)),
         ("rgb(\n1,\n2,\n3\n)", Color::rgb(1, 2, 3)),
         ("hsl(240deg, 100%, 50%)", Color::rgb(0, 0, 255)),
         ("hsl(-120 100% 50%)", Color::rgb(0, 0, 255)),
         ("hsla(0.5turn 100% 50% / 0.2)", Color::rgba(0, 255, 255, 51)),
         ("hsl(100grad 100% 25%)", Color::rgb(64, 128, 0)),
         ("hsl(3.1415927rad 100% 50%)", Color::rgb(0, 255, 255)),
      ] {
         assert_eq!(Color::from_css(text), Some(expected), "{text}");
      }
   }

   #[test]
   fn leaves_out_what_is_no_color() {
      for text in [
         "",
         "#",
         "#12",
         "#12345",
         "#+12345",
         "#ggg",
         "#1234567890",
         "none",
         "rgb(1, 2)",
         "rgb(1, 2, 3, 4, 5)",
         "rgb(a, b, c)",
         "rgb 1 2 3",
         "hsl(1bar 2% 3%)",
         "oklch(1 2 3)",
         "linear-gradient(red, blue)",
         "calc(1 2 3)",
      ] {
         assert_eq!(Color::from_css(text), None, "{text:?}");
      }
   }

   #[test]
   fn names_are_sorted_and_plain() {
      assert!(NAMED.is_sorted_by(|a, b| a.0 < b.0));
      assert!(
         NAMED
            .iter()
            .all(|(name, rgb)| name.bytes().all(|c| c.is_ascii_lowercase()) && *rgb <= 0xFF_FFFF)
      );
   }

   #[test]
   fn colors_survive_the_way_through_hue_and_lightness() {
      for word in (0..=0xFF_FFFF_u32).step_by(251) {
         let color = Color::from_rgba_u32(word << 8 | word & 0xFF);
         assert_eq!(Color::from_hsla(color.to_hsla()), color);
         assert_eq!(Color::from_css(&color.to_hex()), Some(color));
      }
      let faint = Color::rgba(1, 2, 3, 4);
      assert_eq!(
         (
            faint.to_argb_u32(),
            faint.to_hex(),
            faint.with_alpha(255).to_hex()
         ),
         (0x0401_0203, "#01020304".to_owned(), "#010203".to_owned())
      );
   }

   #[test]
   fn lighter_darker_and_between() {
      let slate = Color::rgba(0x40, 0x50, 0x60, 0x70);
      assert!(slate.shift_lightness(0.1).to_hsla().l > slate.to_hsla().l);
      assert_eq!(slate.shift_lightness(5.0), Color::WHITE.with_alpha(0x70));
      assert_eq!(slate.shift_lightness(-5.0), Color::rgba(0, 0, 0, 0x70));
      assert_eq!(slate.mix(Color::WHITE, 0.0), slate);
      assert_eq!(slate.mix(Color::WHITE, 7.0), Color::WHITE);
      assert_eq!(
         Color::rgb(0, 100, 200).mix(Color::rgba(100, 0, 200, 55), 0.5),
         Color::rgba(50, 50, 200, 155)
      );
   }

   #[test]
   fn text_on_a_color_stays_readable() {
      assert!((Color::WHITE.relative_luminance() - 1.0).abs() < 1.0e-5);
      assert_eq!(Color::rgb(20, 20, 30).readable_foreground(), Color::WHITE);
      assert_eq!(Color::rgb(245, 240, 120).readable_foreground(), Color::INK);
   }
}
