use std::sync::Mutex;

use phoenix_themes::{
   Color,
   ResolvedPalette,
   ThemeMode,
   ThemeSpec,
   spec::LOWEST_BACKGROUND,
};

use super::raw::Table;
use crate::switches::locked;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VelacordPalette {
   pub bg_surface: Color,
   pub bg_code:    Color,
   pub border:     Color,
   pub text:       Color,
   pub text_muted: Color,
   pub accent:     Color,
   pub danger:     Color,
   pub positive:   Color,
   pub icon:       Color,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Shown {
   palette: VelacordPalette,
   pages:   [u32; 3],
   cards:   [u32; 2],
}

impl Shown {
   const UNKNOWN: Self = Self {
      palette: VelacordPalette {
         bg_surface: Color::rgb(0x2B, 0x2D, 0x31),
         bg_code:    Color::rgb(0x12, 0x14, 0x1A),
         border:     Color::rgb(0x3F, 0x41, 0x47),
         text:       Color::rgb(0xF2, 0xF3, 0xF5),
         text_muted: Color::rgb(0xB5, 0xBA, 0xC1),
         accent:     Color::rgb(0x58, 0x65, 0xF2),
         danger:     Color::rgb(0xFF, 0x7B, 0x72),
         positive:   Color::rgb(0x7E, 0xE7, 0x87),
         icon:       Color::rgb(0xB5, 0xBA, 0xC1),
      },
      pages:   [0; 3],
      cards:   [0; 2],
   };

   fn in_table(table: &Table) -> Self {
      let first_of = |tokens: [&str; 2], otherwise: Color| {
         let found = tokens.iter().find_map(|token| table.color(token));
         found.unwrap_or(otherwise)
      };
      let argb = |token: &str| table.color(token).map_or(0, Color::to_argb_u32);
      let plain = Self::UNKNOWN.palette;
      Self {
         palette: VelacordPalette {
            bg_surface: first_of(
               ["background-surface-high", "background-base-lower"],
               plain.bg_surface,
            ),
            bg_code:    first_of([LOWEST_BACKGROUND, "background-base-lower"], plain.bg_code),
            border:     first_of(["border-subtle", "border-normal"], plain.border),
            text:       first_of(["text-default", "text-normal"], plain.text),
            text_muted: first_of(["text-muted", "text-subtle"], plain.text_muted),
            accent:     first_of(["background-brand", "brand-500"], plain.accent),
            danger:     first_of(["text-feedback-critical", "status-danger"], plain.danger),
            positive:   first_of(
               ["text-feedback-positive", "status-positive"],
               plain.positive,
            ),
            icon:       first_of(["icon-default", "interactive-icon-default"], plain.icon),
         },
         pages:   [
            LOWEST_BACKGROUND,
            "background-base-lower",
            "background-base-low",
         ]
         .map(argb),
         cards:   ["background-surface-high", "background-surface-higher"].map(argb),
      }
   }
}

static SHOWN: Mutex<Shown> = Mutex::new(Shown::UNKNOWN);

pub fn show(table: &Table) {
   let shown = Shown::in_table(table);
   *locked(&SHOWN) = shown;
}

pub fn forget() {
   *locked(&SHOWN) = Shown::UNKNOWN;
}

#[must_use]
pub fn velacord_palette() -> VelacordPalette {
   locked(&SHOWN).palette
}

#[must_use]
pub fn page_colors() -> [u32; 3] {
   locked(&SHOWN).pages
}

#[must_use]
pub fn card_colors() -> [u32; 2] {
   locked(&SHOWN).cards
}

#[must_use]
pub fn color_to_hsla(color: Color, alpha: Option<f32>) -> [f32; 4] {
   let color = color.to_hsla();
   [color.h, color.s, color.l, alpha.unwrap_or(color.a)]
}

#[must_use]
pub const fn color_to_argb(color: Color) -> u32 {
   color.to_argb_u32()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OverGradient {
   pub accent: Option<u32>,
   pub panel:  Option<u32>,
   pub field:  Option<u32>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Extras {
   soundboard: u32,
   bare:       [bool; 3],
}

static OVER_GRADIENT: Mutex<Option<OverGradient>> = Mutex::new(None);
static EXTRAS: Mutex<Extras> = Mutex::new(Extras {
   soundboard: 0,
   bare:       [false; 3],
});

#[must_use]
pub fn over_gradient() -> Option<OverGradient> {
   *locked(&OVER_GRADIENT)
}

#[must_use]
pub fn soundboard_color() -> u32 {
   locked(&EXTRAS).soundboard
}

#[must_use]
pub fn bare_buttons() -> [bool; 3] {
   locked(&EXTRAS).bare
}

#[derive(PartialEq)]
pub struct Look {
   dark:       ResolvedPalette,
   light:      ResolvedPalette,
   pub shader: bool,
   pub params: bool,
}

impl Look {
   pub fn of(spec: &ThemeSpec) -> Option<Self> {
      let [dark, light] = [ThemeMode::Dark, ThemeMode::Light].map(|mode| spec.resolve(mode));
      (dark.is_active() || light.is_active()).then(|| {
         Self {
            dark,
            light,
            shader: spec.has_shader,
            params: spec.reads_params(),
         }
      })
   }

   const fn seen(&self, mode: ThemeMode) -> &ResolvedPalette {
      match mode {
         ThemeMode::Light => &self.light,
         ThemeMode::Dark => &self.dark,
      }
   }

   pub const fn radius(&self, mode: ThemeMode) -> Option<f32> {
      self.seen(mode).radius_scale
   }

   fn argb(&self, mode: ThemeMode, token: &str) -> Option<u32> {
      let color = self.seen(mode).tokens.get(token)?;
      Some(color.to_argb_u32())
   }

   pub fn over_gradient(&self, mode: ThemeMode) -> Option<OverGradient> {
      let wanted = !self.shader && self.argb(mode, "velacord-over-gradient").is_some();
      wanted.then(|| {
         OverGradient {
            accent: self.argb(mode, "switch-background-selected-default"),
            panel:  self.argb(mode, "background-base-low"),
            field:  self.argb(mode, "chat-background-default"),
         }
      })
   }
}

pub struct Painted {
   pub table:  Table,
   pub mode:   ThemeMode,
   pub own:    bool,
   pub radius: Option<f32>,
}

pub fn paint(look: Option<&Look>, base: &Table, mode: ThemeMode) -> Painted {
   let mut painted = Painted {
      table: base.clone(),
      mode,
      own: false,
      radius: None,
   };
   let Some(look) = look else {
      return painted;
   };
   let solid;
   let mut palette = look.seen(mode);
   if look.shader && !crate::backdrop::drawn() {
      let behind = base.color(LOWEST_BACKGROUND);
      solid = palette.opaque(behind.unwrap_or(Color::rgb(0, 0, 0)));
      palette = &solid;
   }
   for (token, &color) in &palette.tokens {
      painted.own |= painted.table.paint(token, color);
   }
   painted.radius = palette.radius_scale;
   if painted.own {
      painted.mode = palette.mode;
   }
   painted
}

pub fn keep_gradient(look: Option<&Look>, mode: ThemeMode, gradient: Option<u8>) -> Option<u8> {
   let over = look
      .filter(|_| gradient.is_some())
      .and_then(|look| look.over_gradient(mode));
   *locked(&OVER_GRADIENT) = over;
   gradient.filter(|_| over.is_some())
}

pub fn remember_extras(look: Option<&Look>, mode: ThemeMode) -> bool {
   const FAINTEST: u32 = 0x0100_0000;
   let color = |token| look?.argb(mode, token);
   let extras = Extras {
      soundboard: color("velacord-soundboard").unwrap_or(0),
      bare:       [
         "velacord-discord-button",
         "velacord-plus-button",
         "velacord-compass-button",
      ]
      .map(|token| color(token).is_some_and(|color| color < FAINTEST)),
   };
   let mut known = locked(&EXTRAS);
   let changed = *known != extras;
   *known = extras;
   changed
}

pub fn mode_of(table: &Table) -> ThemeMode {
   let brightness = |token| Some(table.color(token)?.relative_luminance());
   let Some(behind) = brightness("background-base-low") else {
      return ThemeMode::Dark;
   };
   if behind > brightness("text-default").unwrap_or(0.35) {
      ThemeMode::Light
   } else {
      ThemeMode::Dark
   }
}
