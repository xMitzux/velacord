mod aliases;
mod paint;
mod slots;

pub use aliases::{
   ALIASES,
   Alias,
   Evidence,
};
pub use paint::{
   Coverage,
   Painted,
};
pub use slots::{
   Confidence,
   Mismatch,
   RAW_ALIASES,
   RawRef,
   SLOTS,
   Slot,
   SlotMap,
};

use crate::{
   color::Color,
   css::ThemeMode,
};

pub type Rgba = [f32; 4];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Base {
   Dark,
   Light,
   Midnight,
   Darker,
}

impl Base {
   pub const ALL: [Self; 4] = [Self::Dark, Self::Light, Self::Midnight, Self::Darker];

   #[must_use]
   pub const fn index(self) -> usize {
      self as usize
   }

   #[must_use]
   pub const fn mode(self) -> ThemeMode {
      match self {
         Self::Light => ThemeMode::Light,
         Self::Dark | Self::Midnight | Self::Darker => ThemeMode::Dark,
      }
   }
}

#[must_use]
pub fn to_rgba(color: Color) -> Rgba {
   [color.r, color.g, color.b, color.a].map(|channel| f32::from(channel) / 255.0)
}

#[must_use]
pub fn from_rgba(rgba: Rgba) -> Color {
   let [r, g, b, a] = rgba.map(|channel| {
      let scaled = (crate::color::clamp01(channel) * 255.0).round();
      #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
      let byte = scaled as u8;
      byte
   });
   Color::rgba(r, g, b, a)
}
