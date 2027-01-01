use std::sync::Mutex;

use phoenix_themes::{
   Color,
   FinalPalette,
   LightOrDark,
   ThemePlan,
   spec::DARKEST_GROUND,
};

use super::raw::Table;
use crate::switches::locked;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VelacordPalette {
   pub raised_back: Color,
   pub code_back:   Color,
   pub border:      Color,
   pub text:        Color,
   pub quiet_text:  Color,
   pub accent:      Color,
   pub danger:      Color,
   pub approve:     Color,
   pub icon:        Color,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Shown {
   palette: VelacordPalette,
   pages:   [u32; 3],
   cards:   [u32; 2],
   raised:  u32,
   field:   u32,
}

impl Shown {
   const UNKNOWN: Self = Self {
      palette: VelacordPalette {
         raised_back: Color::rgb(0x2B, 0x2D, 0x31),
         code_back:   Color::rgb(0x12, 0x14, 0x1A),
         border:      Color::rgb(0x3F, 0x41, 0x47),
         text:        Color::rgb(0xF2, 0xF3, 0xF5),
         quiet_text:  Color::rgb(0xB5, 0xBA, 0xC1),
         accent:      Color::rgb(0x58, 0x65, 0xF2),
         danger:      Color::rgb(0xFF, 0x7B, 0x72),
         approve:     Color::rgb(0x7E, 0xE7, 0x87),
         icon:        Color::rgb(0xB5, 0xBA, 0xC1),
      },
      pages:   [0; 3],
      cards:   [0; 2],
      raised:  0,
      field:   0,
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
            raised_back: first_of(
               ["background-surface-high", "background-base-lower"],
               plain.raised_back,
            ),
            code_back:   first_of([DARKEST_GROUND, "background-base-lower"], plain.code_back),
            border:      first_of(["border-subtle", "border-normal"], plain.border),
            text:        first_of(["text-default", "text-normal"], plain.text),
            quiet_text:  first_of(["text-muted", "text-subtle"], plain.quiet_text),
            accent:      first_of(["background-brand", "brand-500"], plain.accent),
            danger:      first_of(["text-feedback-critical", "status-danger"], plain.danger),
            approve:     first_of(["text-feedback-positive", "status-positive"], plain.approve),
            icon:        first_of(["icon-default", "interactive-icon-default"], plain.icon),
         },
         pages:   [
            DARKEST_GROUND,
            "background-base-lower",
            "background-base-low",
         ]
         .map(argb),
         cards:   ["background-surface-high", "background-surface-higher"].map(argb),
         raised:  argb("background-surface-highest"),
         field:   argb("chat-background-default"),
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

pub fn raised_color() -> u32 {
   locked(&SHOWN).raised
}

pub fn field_color() -> u32 {
   locked(&SHOWN).field
}

#[must_use]
pub fn color_as_hsla(color: Color) -> [f32; 4] {
   let color = color.into_hsla();
   [color.h, color.s, color.l, color.a]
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
   dark:       FinalPalette,
   light:      FinalPalette,
   pub shader: bool,
   pub params: bool,
}

impl Look {
   pub fn of(spec: &ThemePlan) -> Option<Self> {
      let [dark, light] = [LightOrDark::Dark, LightOrDark::Light].map(|mode| spec.resolve(mode));
      (dark.is_active() || light.is_active()).then(|| {
         Self {
            dark,
            light,
            shader: spec.has_shader,
            params: spec.understands_params(),
         }
      })
   }

   const fn seen(&self, mode: LightOrDark) -> &FinalPalette {
      match mode {
         LightOrDark::Light => &self.light,
         LightOrDark::Dark => &self.dark,
      }
   }

   pub const fn radius(&self, mode: LightOrDark) -> Option<f32> {
      self.seen(mode).radius_scale
   }

   fn argb(&self, mode: LightOrDark, token: &str) -> Option<u32> {
      let color = self.seen(mode).tokens.get(token)?;
      Some(color.to_argb_u32())
   }

   pub fn over_gradient(&self, mode: LightOrDark) -> Option<OverGradient> {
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
   pub mode:   LightOrDark,
   pub own:    bool,
   pub radius: Option<f32>,
}

pub fn paint(look: Option<&Look>, base: &Table, mode: LightOrDark) -> Painted {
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
   if look.shader {
      let behind = base.color(DARKEST_GROUND);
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

pub fn keep_gradient(look: Option<&Look>, mode: LightOrDark, gradient: Option<u8>) -> Option<u8> {
   let over = look
      .filter(|_| gradient.is_some())
      .and_then(|look| look.over_gradient(mode));
   *locked(&OVER_GRADIENT) = over;
   gradient.filter(|_| over.is_some())
}

pub fn remember_extras(look: Option<&Look>, mode: LightOrDark) -> bool {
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

pub fn mode_of(table: &Table) -> LightOrDark {
   let brightness = |token| Some(table.color(token)?.how_bright());
   let Some(behind) = brightness("background-base-low") else {
      return LightOrDark::Dark;
   };
   if behind > brightness("text-default").unwrap_or(0.35) {
      LightOrDark::Light
   } else {
      LightOrDark::Dark
   }
}
