use velacord_sdk::glass::{
   DiscordTheme,
   Ground,
};

use crate::{
   design::{
      dark_enough,
      mixed,
   },
   picture::Blend,
};

const SHOWN: f64 = 0.37;
const WEAKEST: f64 = 0.3;
const STRONGEST: f64 = 0.496;

type Stops = &'static [(f64, u32)];

const THEMES: [(u32, f64, Stops); 23] = [
   (0, 0.0, &[
      (0.00, 0xD0_E4B1),
      (0.52, 0xAE_DCAD),
      (1.00, 0xA5_D8D1),
   ]),
   (1, 0.0, &[
      (0.00, 0xF6_BFA8),
      (0.34, 0xF6_C0A8),
      (0.68, 0xF9_D796),
      (1.00, 0xF9_D796),
   ]),
   (2, 149.0, &[
      (0.00, 0x92_BACD),
      (0.26, 0xBB_BCDA),
      (0.48, 0xBC_BCDA),
      (0.74, 0x98_BBCE),
      (1.00, 0x98_BBCE),
   ]),
   (3, 38.0, &[
      (0.00, 0xF7_D1D9),
      (0.35, 0xF6_E9C8),
      (0.67, 0xD3_ECCE),
      (1.00, 0xCC_ECCE),
   ]),
   (4, 154.0, &[
      (0.00, 0xC9_94B9),
      (0.48, 0xE0_C5AE),
      (0.76, 0xD1_C89A),
      (1.00, 0xD1_C89A),
   ]),
   (5, 0.0, &[(0.00, 0xD4_E0FF), (1.00, 0xFD_D2D6)]),
   (6, 0.0, &[
      (0.00, 0xE8_EFCE),
      (0.34, 0xD6_F0D9),
      (0.64, 0xD2_F1F2),
      (1.00, 0xCF_DAFD),
   ]),
   (7, 39.0, &[
      (0.00, 0xF4_EEEC),
      (0.34, 0xEE_E6D7),
      (0.52, 0xEF_EACF),
      (1.00, 0xEF_EACF),
   ]),
   (8, 142.0, &[
      (0.00, 0x39_1F71),
      (0.28, 0x3C_216F),
      (0.72, 0xAE_653C),
      (1.00, 0xB0_673C),
   ]),
   (9, 129.0, &[
      (0.04, 0x0B_929A),
      (0.26, 0x3F_0CB1),
      (0.40, 0x7E_0A8D),
      (0.56, 0x7B_3FC7),
      (0.76, 0x1F_6DB4),
      (0.90, 0x1A_6FB3),
   ]),
   (10, 162.0, &[
      (0.00, 0x06_0A03),
      (0.30, 0x24_3D2D),
      (0.50, 0x38_402A),
      (0.66, 0x46_6044),
      (0.82, 0x81_703D),
      (1.00, 0x8E_743B),
   ]),
   (11, 65.0, &[
      (0.00, 0x7B_0707),
      (0.17, 0x74_0707),
      (0.72, 0x02_0000),
      (1.00, 0x00_0000),
   ]),
   (12, 48.0, &[
      (0.00, 0x4B_44B8),
      (0.62, 0x11_0628),
      (1.00, 0x0F_0624),
   ]),
   (13, 171.0, &[(0.00, 0x6E_4433), (1.00, 0x72_3436)]),
   (14, 0.0, &[
      (0.00, 0x75_83A9),
      (0.17, 0x73_81A5),
      (0.85, 0x52_4256),
      (1.00, 0x52_3D51),
   ]),
   (15, 0.0, &[
      (0.00, 0x56_6A68),
      (0.52, 0x46_6A5D),
      (1.00, 0x50_604E),
   ]),
   (17, 149.0, &[
      (0.00, 0x2A_6882),
      (0.26, 0x46_477B),
      (0.48, 0x46_467B),
      (0.72, 0x30_6181),
      (1.00, 0x2D_6481),
   ]),
   (18, 0.0, &[
      (0.00, 0x90_2C79),
      (0.50, 0x64_4D94),
      (1.00, 0x01_867E),
   ]),
   (19, 70.0, &[
      (0.00, 0x6C_6054),
      (0.15, 0x69_5D4E),
      (0.60, 0x49_371B),
      (1.00, 0x49_3519),
   ]),
   (20, 161.0, &[
      (0.00, 0x8B_1258),
      (0.20, 0x8D_1854),
      (0.50, 0x9B_561B),
      (0.80, 0xB8_831E),
      (1.00, 0xBA_851E),
   ]),
   (21, 59.0, &[
      (0.00, 0x00_036A),
      (0.35, 0x1A_695D),
      (0.51, 0x10_737A),
      (0.72, 0x14_1D94),
      (1.00, 0x01_1127),
   ]),
   (22, 48.0, &[
      (0.00, 0x24_37C7),
      (0.63, 0x1E_186B),
      (1.00, 0x1E_1666),
   ]),
   (23, 135.0, &[
      (0.00, 0x3C_33CC),
      (0.34, 0x8D_03C1),
      (0.66, 0xCA_507A),
      (1.00, 0xC7_7909),
   ]),
];

#[derive(Clone, Debug, Default, PartialEq, velacord_sdk::FromJson, velacord_sdk::ToJson)]
pub struct Kept {
   #[json(usual)]
   plain:      u32,
   #[json(usual)]
   ready_made: Option<u32>,
   #[json(usual)]
   colors:     Vec<u32>,
   #[json(usual)]
   places:     Vec<f64>,
   #[json(usual)]
   angle:      u32,
   #[json(usual)]
   strength:   u32,
}

impl From<DiscordTheme> for Kept {
   fn from(theme: DiscordTheme) -> Self {
      Self {
         plain:      match theme.ground {
            Ground::Ash => 0x32_3339,
            Ground::Light => 0xF3_F3F4,
            Ground::Dark => 0x1D_1D21,
            Ground::Onyx => 0x00_0000,
         },
         ready_made: theme.ready_made,
         colors:     theme.colors,
         places:     theme.places.into_iter().map(f64::from).collect(),
         angle:      theme.angle,
         strength:   theme.strength,
      }
   }
}

impl Kept {
   pub fn unknown() -> Self {
      Self {
         plain: 0x32_3339,
         ..Self::default()
      }
   }

   pub fn blend(&self) -> Blend {
      self
         .home_made()
         .or_else(|| ready_made(self.ready_made?))
         .unwrap_or_else(|| plain(self.plain))
   }

   fn home_made(&self) -> Option<Blend> {
      if self.colors.is_empty() {
         return None;
      }
      let strength = f64::from(self.strength.min(100)) / 100.0;
      let share = (STRONGEST - WEAKEST).mul_add(strength, WEAKEST);
      let stops = places(&self.places, self.colors.len())
         .into_iter()
         .zip(&self.colors)
         .map(|(place, color)| (place, shown(*color, share)));
      Some(Blend::turned(f64::from(self.angle % 360), stops.collect()))
   }
}

fn plain(color: u32) -> Blend {
   Blend::turned(0.0, vec![(0.0, dark_enough(color))])
}

fn shown(color: u32, share: f64) -> u32 {
   dark_enough(mixed(0, color, share))
}

fn ready_made(wanted: u32) -> Option<Blend> {
   let (_, angle, stops) = THEMES.iter().find(|(number, ..)| *number == wanted)?;
   let stops = stops
      .iter()
      .map(|(place, color)| (*place, shown(*color, SHOWN)));
   Some(Blend::turned(*angle, stops.collect()))
}

fn places(given: &[f64], count: usize) -> Vec<f64> {
   let most = if given.iter().any(|place| *place > 1.0) {
      100.0
   } else {
      1.0
   };
   let places = given.iter().map(|place| place / most).collect::<Vec<_>>();
   let rises = places.is_sorted() && places.iter().all(|place| (0.0..=1.0).contains(place));
   if places.len() == count && rises {
      return places;
   }
   let steps = u16::try_from(count.saturating_sub(1).max(1)).unwrap_or(1);
   (0..count)
      .map(|at| f64::from(u16::try_from(at).unwrap_or(0)) / f64::from(steps))
      .collect()
}

#[cfg(test)]
mod tests {
   use super::*;

   fn two_colors(strength: u32) -> Kept {
      Kept {
         colors: vec![0xE5_5AE7, 0xFF_7A00],
         strength,
         ..Kept::unknown()
      }
   }

   fn finished(number: u32) -> Kept {
      Kept {
         ready_made: Some(number),
         ..Kept::unknown()
      }
   }

   #[test]
   fn own_colors_are_as_strong_as_discord_shows_them() {
      let measured = [
         (0, 0x45_1B45, 0x4C_2400),
         (30, 0x52_2052, 0x5B_2B00),
         (65, 0x61_2662, 0x6C_3300),
         (76, 0x67_2867, 0x72_3600),
         (100, 0x72_2D72, 0x7E_3C00),
      ];
      for (strength, below, above) in measured {
         let blend = two_colors(strength).blend();
         for (place, seen) in [(1.0, below), (0.0, above)] {
            let painted = blend.at(0.5, place);
            let [_, seen @ ..] = dark_enough(seen).to_be_bytes();
            let is_close = painted.iter().zip(seen).all(|(a, b)| a.abs_diff(b) <= 2);
            assert!(is_close, "{strength} %: {painted:?} instead of {seen:?}");
         }
      }
   }

   #[test]
   fn places_and_direction_of_own_colors_count() {
      for quarter in [0.25, 25.0] {
         let blend = Kept {
            places: vec![0.0, quarter],
            angle: 90,
            ..two_colors(100)
         }
         .blend();
         assert_eq!(blend.at(0.25, 0.1), blend.at(1.0, 0.9));
         assert_ne!(blend.at(0.0, 0.5), blend.at(0.25, 0.5));
      }
      for broken in [vec![], vec![0.5], vec![0.9, 0.1], vec![-1.0, 1.0], vec![
         f64::NAN,
         1.0,
      ]] {
         let theme = Kept {
            places: broken,
            ..two_colors(100)
         };
         assert_eq!(theme.blend(), two_colors(100).blend());
      }
   }

   #[test]
   fn every_ready_made_theme_is_found_and_dark_enough() {
      let usual = Kept::unknown().blend();
      for (number, ..) in THEMES {
         let blend = finished(number).blend();
         assert_ne!(blend, usual, "{number}");
         for (_, color) in &blend.stops {
            assert_eq!(dark_enough(*color), *color, "{number}");
         }
      }
      assert_eq!(finished(99).blend(), usual);
   }

   #[test]
   fn without_nitro_colors_the_usual_background_stays() {
      let of = |ground| {
         Kept::from(DiscordTheme {
            ground,
            ready_made: None,
            colors: Vec::new(),
            places: Vec::new(),
            angle: 0,
            strength: 0,
         })
      };
      assert_eq!(of(Ground::Ash), Kept::unknown());
      assert_eq!(of(Ground::Onyx).blend(), plain(0));
      assert_ne!(of(Ground::Dark).blend(), of(Ground::Ash).blend());
   }
}
