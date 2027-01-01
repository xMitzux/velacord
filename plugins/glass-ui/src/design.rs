use velacord_sdk::{
   glass::{
      Lens,
      Pane,
      Sight,
   },
   looks::{
      Room,
      Side,
      Surfaces,
   },
};

use crate::{
   on_dark,
   picture::Blend,
   window::Colored,
};

pub const BLUR_MOST: f64 = 40.0;
pub const DIM_MOST: f64 = 90.0;
pub const COLOR_LEAST: f64 = 50.0;
pub const COLOR_MOST: f64 = 200.0;
pub const CORNERS_MOST: f64 = 23.0;
const GAP: f32 = 16.0;
const SHADOW: f32 = 0.3;
const ROUNDER: f64 = 0.0273;
const BETWEEN_AREAS: u32 = 0x3000_0008;
const DARK_ENOUGH: f64 = 70.0;
const FIELD_LIGHT: f64 = 0.11;
const FLOAT_LEAST: f64 = 90.0;
const WHITE: u32 = 0xFF_FFFF;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Behind {
   Wallpaper,
   Picture,
   Discord,
   Gradient,
   Color,
   Blurred,
   Clear,
}

impl Behind {
   pub const ALL: [Self; 7] = [
      Self::Wallpaper,
      Self::Picture,
      Self::Discord,
      Self::Gradient,
      Self::Color,
      Self::Blurred,
      Self::Clear,
   ];

   pub const fn key(self) -> &'static str {
      match self {
         Self::Wallpaper => "wallpaper",
         Self::Picture => "picture",
         Self::Discord => "discord",
         Self::Gradient => "gradient",
         Self::Color => "color",
         Self::Blurred => "blurred",
         Self::Clear => "clear",
      }
   }

   pub const fn label(self) -> &'static str {
      match self {
         Self::Wallpaper => "Your Windows wallpaper",
         Self::Picture => "Your own picture",
         Self::Discord => "Your Discord theme",
         Self::Gradient => "Three colors that blend",
         Self::Color => "One color",
         Self::Blurred => "See through to your desktop, blurred",
         Self::Clear => "See through to your desktop, clear",
      }
   }

   pub fn from_key(key: &str) -> Option<Self> {
      Self::ALL.into_iter().find(|behind| behind.key() == key)
   }

   pub const fn is_desktop(self) -> bool {
      matches!(self, Self::Blurred | Self::Clear)
   }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Can {
   pub bend:         bool,
   pub show_desktop: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Area {
   Servers,
   Channels,
   Chat,
   Members,
   MessageBox,
   Menus,
   Windows,
}

impl Area {
   pub const ALL: [Self; 7] = [
      Self::Servers,
      Self::Channels,
      Self::Chat,
      Self::Members,
      Self::MessageBox,
      Self::Menus,
      Self::Windows,
   ];

   pub const fn label(self) -> &'static str {
      match self {
         Self::Servers => "Server bar",
         Self::Channels => "Channel list and your own panel",
         Self::Chat => "Chat",
         Self::Members => "Member list",
         Self::MessageBox => "Message box",
         Self::Menus => "Menus and profile cards",
         Self::Windows => "Settings and other windows",
      }
   }

   pub const fn least(self) -> f64 {
      match self {
         Self::Menus | Self::Windows => FLOAT_LEAST,
         _ => 0.0,
      }
   }
}

#[derive(Clone, Debug, Default, PartialEq, velacord_sdk::FromJson, velacord_sdk::ToJson)]
pub struct Design {
   #[json(usual)]
   behind:      String,
   #[json(usual)]
   pub picture: Option<String>,
   #[json(usual)]
   pub colors:  Vec<u32>,
   #[json(usual)]
   pub blur:    f64,
   #[json(usual)]
   pub dim:     f64,
   #[json(usual)]
   pub color:   f64,
   #[json(usual)]
   pub tint:    u32,
   #[json(usual)]
   pub corners: f64,
   #[json(usual)]
   pub soft:    f64,
   #[json(usual)]
   pub bend:    f64,
   #[json(usual)]
   pub light:   f64,
   #[json(usual)]
   pub line:    f64,
   #[json(usual)]
   pub solid:   Vec<f64>,
}

pub struct Preset {
   pub name: &'static str,
   behind:   Option<Behind>,
   colors:   Option<[u32; 3]>,
   tint:     Option<u32>,
   blur:     Option<f64>,
   dim:      f64,
   color:    f64,
   corners:  f64,
   soft:     f64,
   bend:     f64,
   light:    f64,
   line:     f64,
   solid:    [f64; 7],
}

pub const PRESETS: [Preset; 6] = [
   Preset {
      name:    "See Through",
      behind:  Some(Behind::Blurred),
      colors:  None,
      tint:    Some(0x0B_0D16),
      blur:    Some(0.0),
      dim:     0.0,
      color:   145.0,
      corners: 22.0,
      soft:    9.0,
      bend:    100.0,
      light:   100.0,
      line:    36.0,
      solid:   [50.0, 50.0, 58.0, 50.0, 0.0, 96.0, 96.0],
   },
   Preset {
      name:    "Liquid Glass",
      behind:  Some(Behind::Wallpaper),
      colors:  None,
      tint:    Some(0x0B_0D16),
      blur:    Some(0.0),
      dim:     0.0,
      color:   145.0,
      corners: 22.0,
      soft:    9.0,
      bend:    100.0,
      light:   100.0,
      line:    36.0,
      solid:   [50.0, 50.0, 58.0, 50.0, 0.0, 96.0, 96.0],
   },
   Preset {
      name:    "Frosted",
      behind:  Some(Behind::Gradient),
      colors:  Some([0x1B_1F3B, 0x3F_2B56, 0x16_222A]),
      tint:    Some(0x1E_1F22),
      blur:    Some(0.0),
      dim:     25.0,
      color:   110.0,
      corners: 12.0,
      soft:    18.0,
      bend:    0.0,
      light:   0.0,
      line:    30.0,
      solid:   [40.0, 40.0, 30.0, 35.0, 22.0, 96.0, 96.0],
   },
   Preset {
      name:    "Aurora",
      behind:  Some(Behind::Gradient),
      colors:  Some([0x0F_2027, 0x26_4854, 0x6F_42C1]),
      tint:    Some(0x0B_1A22),
      blur:    Some(12.0),
      dim:     15.0,
      color:   140.0,
      corners: 16.0,
      soft:    24.0,
      bend:    0.0,
      light:   0.0,
      line:    45.0,
      solid:   [25.0, 28.0, 18.0, 25.0, 35.0, 94.0, 94.0],
   },
   Preset {
      name:    "Midnight",
      behind:  Some(Behind::Color),
      colors:  Some([0x05_070D; 3]),
      tint:    Some(0x0D_1117),
      blur:    Some(0.0),
      dim:     0.0,
      color:   100.0,
      corners: 8.0,
      soft:    10.0,
      bend:    0.0,
      light:   0.0,
      line:    20.0,
      solid:   [70.0, 65.0, 55.0, 65.0, 75.0, 96.0, 96.0],
   },
   Preset {
      name:    "Barely There",
      behind:  None,
      colors:  None,
      tint:    None,
      blur:    None,
      dim:     35.0,
      color:   100.0,
      corners: 14.0,
      soft:    30.0,
      bend:    0.0,
      light:   0.0,
      line:    55.0,
      solid:   [12.0, 14.0, 8.0, 12.0, 22.0, 92.0, 92.0],
   },
];

const ICONS: [&str; 10] = [
   "channel-icon",
   "chat-input-action-button-icon-default-tint",
   "chat-input-icon-default-tint",
   "control-icon-only-icon-default",
   "icon-muted",
   "icon-subtle",
   "input-icon-default",
   "interactive-icon-default",
   "redesign-activity-card-badge-icon",
   "voice-channel-user-limit-icon",
];

#[expect(
   clippy::cast_possible_truncation,
   clippy::cast_sign_loss,
   reason = "held within one byte"
)]
const fn byte(value: f64) -> u8 {
   value.round().clamp(0.0, 255.0) as u8
}

#[expect(clippy::cast_possible_truncation, reason = "small settings")]
const fn small(value: f64) -> f32 {
   value as f32
}

pub fn mixed(from: u32, to: u32, share: f64) -> u32 {
   let [from, to] = [from, to].map(u32::to_be_bytes);
   let [red, green, blue] = [1, 2, 3].map(|at| {
      let [from, to] = [from[at], to[at]].map(f64::from);
      byte((to - from).mul_add(share, from))
   });
   u32::from_be_bytes([0, red, green, blue])
}

fn with_strength(color: u32, percent: f64) -> u32 {
   (u32::from(byte(percent * 2.55)) << 24) | color
}

fn css_color(color: u32, share: f64) -> String {
   format!("#{color:06x}{:02x}", byte(share * 255.0))
}

fn brightness(color: u32) -> f64 {
   let [_, red, green, blue] = color.to_be_bytes().map(f64::from);
   red.mul_add(0.299, green.mul_add(0.587, blue * 0.114))
}

pub fn dark_enough(color: u32) -> u32 {
   let bright = brightness(color);
   if bright > DARK_ENOUGH {
      mixed(0, color, DARK_ENOUGH / bright)
   } else {
      color
   }
}

fn held(value: f64, least: f64, most: f64) -> f64 {
   if value.is_finite() {
      value.clamp(least, most)
   } else {
      least
   }
}

fn colors_file([first, middle, last]: [u32; 3]) -> String {
   format!("colors-{first:06x}-{middle:06x}-{last:06x}.png")
}

pub fn parsed(text: &str) -> Option<u32> {
   let digits = text.trim().trim_start_matches('#');
   let is_color = digits.len() == 6 && digits.bytes().all(|digit| digit.is_ascii_hexdigit());
   is_color
      .then(|| u32::from_str_radix(digits, 16).ok())
      .flatten()
}

impl Design {
   pub fn untouched() -> Self {
      let mut design = Self {
         colors: vec![0x1B_1F3B, 0x3F_2B56, 0x16_222A],
         ..Self::default()
      };
      design.dress_like(&PRESETS[0]);
      design
   }

   pub fn mended(mut self) -> Self {
      let usual = Self::untouched();
      if Behind::from_key(&self.behind).is_none() {
         self.behind = usual.behind;
      }
      if self.colors.len() != usual.colors.len() {
         self.colors = usual.colors;
      }
      if self.solid.len() != usual.solid.len() {
         self.solid = usual.solid;
      }
      for color in self.colors.iter_mut().chain([&mut self.tint]) {
         *color &= WHITE;
      }
      for (solid, area) in self.solid.iter_mut().zip(Area::ALL) {
         *solid = held(*solid, area.least(), 100.0);
      }
      self.blur = held(self.blur, 0.0, BLUR_MOST);
      self.soft = held(self.soft, 0.0, BLUR_MOST);
      self.dim = held(self.dim, 0.0, DIM_MOST);
      self.color = held(self.color, COLOR_LEAST, COLOR_MOST);
      self.corners = held(self.corners, 0.0, CORNERS_MOST);
      for share in [&mut self.bend, &mut self.light, &mut self.line] {
         *share = held(*share, 0.0, 100.0);
      }
      self
   }

   pub fn dress_like(&mut self, preset: &Preset) {
      let keeps_own_picture =
         preset.behind == Some(Behind::Wallpaper) && self.behind() == Behind::Picture;
      if let Some(behind) = preset.behind.filter(|_| !keeps_own_picture) {
         self.set_behind(behind);
      }
      if let Some(colors) = preset.colors {
         self.colors = colors.to_vec();
      }
      self.tint = preset.tint.unwrap_or(self.tint);
      self.blur = preset.blur.unwrap_or(self.blur);
      self.dim = preset.dim;
      self.color = preset.color;
      self.corners = preset.corners;
      self.soft = preset.soft;
      self.bend = preset.bend;
      self.light = preset.light;
      self.line = preset.line;
      self.solid = preset.solid.to_vec();
   }

   pub fn preset(&self) -> Option<&'static Preset> {
      PRESETS.iter().find(|preset| {
         let mut dressed = self.clone();
         dressed.dress_like(preset);
         dressed == *self
      })
   }

   pub fn behind(&self) -> Behind {
      match Behind::from_key(&self.behind) {
         None => Behind::Wallpaper,
         Some(Behind::Picture) if self.picture.is_none() => Behind::Wallpaper,
         Some(behind) => behind,
      }
   }

   pub fn set_behind(&mut self, behind: Behind) {
      behind.key().clone_into(&mut self.behind);
   }

   pub fn color_of(&self, of: Colored) -> u32 {
      match of {
         Colored::Tint => self.tint,
         Colored::Blend(at) => self.colors.get(at).copied().unwrap_or(0),
      }
   }

   pub fn set_color(&mut self, of: Colored, color: u32) {
      let place = match of {
         Colored::Tint => Some(&mut self.tint),
         Colored::Blend(at) => self.colors.get_mut(at),
      };
      if let Some(place) = place {
         *place = color;
      }
   }

   pub fn set_solid(&mut self, area: Area, solid: f64) {
      if let Some(place) = self.solid.get_mut(area as usize) {
         *place = solid;
      }
   }

   pub fn solid(&self, area: Area) -> f64 {
      self.solid.get(area as usize).copied().unwrap_or(100.0)
   }

   pub fn blend(&self, theme: &Blend) -> Option<Blend> {
      let [first, middle, last] = *self.colors.as_array()?;
      match self.behind() {
         Behind::Discord => Some(theme.clone()),
         Behind::Gradient => Some(Blend::corners([first, middle, last])),
         Behind::Color => Some(Blend::corners([first; 3])),
         _ => None,
      }
   }

   pub fn picture_file(&self, theme: &Blend) -> Option<String> {
      let [first, middle, last] = *self.colors.as_array()?;
      match self.behind() {
         Behind::Picture => self.picture.clone(),
         Behind::Discord => Some(theme.file()),
         Behind::Gradient => Some(colors_file([first, middle, last])),
         Behind::Color => Some(colors_file([first; 3])),
         _ => None,
      }
   }

   fn raised(&self) -> u32 {
      mixed(dark_enough(self.tint), WHITE, 0.08)
   }

   pub fn css(&self) -> String {
      let tint = dark_enough(self.tint);
      let raised = self.raised();
      let [menu, higher, highest] = [raised, mixed(tint, WHITE, 0.12), mixed(tint, WHITE, 0.155)]
         .map(|color| css_color(color, 1.0));
      let ground = css_color(raised, 0.004);
      let share = self.solid(Area::MessageBox) / 100.0;
      let light = FIELD_LIGHT * (1.0 - share);
      let field = css_color(mixed(WHITE, raised, share / (share + light)), share + light);
      let [quiet, hint, icon] =
         [0.78, 0.72, 0.86].map(|share| css_color(mixed(tint, WHITE, share), 1.0));
      let icons = ICONS.map(|name| format!(" --{name}: {icon};")).concat();
      let round = ROUNDER.mul_add(self.corners, 1.0);
      let rest = on_dark::css(&menu);
      format!(
         "/* @mode dark */ :root {{ --app-frame-background: #00000000; --app-frame-border: \
          #00000000; --border-subtle: #00000000; --background-base-lowest: {ground}; \
          --background-base-lower: {ground}; --background-surface-high: {menu}; \
          --background-surface-higher: {higher}; --background-surface-highest: {highest}; \
          --modal-background: {menu}; --modal-footer-background: {menu}; \
          --card-background-default: {highest}; --user-profile-gradient-background: {menu}; \
          --user-profile-container-background: #00000000; --user-profile-overlay-background: \
          {highest}; --background-base-low: {field}; --chat-background-default: {field}; \
          --channeltextarea-background: {field}; \
          --channel-text-area-placeholder: {hint}; --input-placeholder-text-default: {hint}; --input-background-default: #ffffff12; \
          --input-border-default: #ffffff21; --switch-background-default: #ffffff2e; \
          --switch-background-hover: #ffffff3d; --switch-border-default: #ffffff33; \
          --switch-border-hover: #ffffff47; --text-normal: #f4f5fb; --text-muted: {quiet}; \
          --radius-scale: {round:.2};{icons}{rest} }}"
      )
   }

   pub fn room(&self) -> Room {
      let tint = dark_enough(self.tint);
      let pane = |area| with_strength(tint, self.solid(area));
      let float = |area| with_strength(self.raised(), self.solid(area));
      Room {
         servers:       Side::Left,
         channels:      Side::Left,
         members:       Side::Right,
         panel_above:   false,
         channel_width: 1.0,
         surfaces:      Some(Surfaces {
            corners:  small(self.corners),
            gap:      GAP,
            frame:    BETWEEN_AREAS,
            servers:  pane(Area::Servers),
            channels: pane(Area::Channels),
            chat:     pane(Area::Chat),
            members:  pane(Area::Members),
            panel:    pane(Area::Channels),
            menus:    float(Area::Menus),
            profile:  float(Area::Menus),
            windows:  float(Area::Windows),
            call:     0,
         }),
         backdrop:      None,
      }
   }

   pub fn shows_desktop(&self, can: Can) -> bool {
      can.show_desktop && (self.behind().is_desktop() || !can.bend)
   }

   pub fn pane(&self, can: Can, theme: &Blend) -> Pane {
      let share = |percent: f64| small(percent / 100.0);
      let behind = self.behind();
      let is_desktop = self.shows_desktop(can);
      Pane {
         sight: match behind {
            Behind::Clear if is_desktop => Sight::Clear,
            _ if is_desktop => Sight::Frosted,
            _ => Sight::Hidden,
         },
         rim:   share(self.line),
         shine: share(self.light) / 2.0,
         sheen: share(self.light) / 2.0,
         lens:  (can.bend || !is_desktop).then(|| {
            Lens {
               picture:    self.picture_file(theme),
               bend:       share(self.bend),
               light:      share(self.light),
               saturation: share(self.color),
               dim:        share(self.dim),
               blur:       small(self.blur),
               soft:       small(self.soft),
               shadow:     SHADOW,
            }
         }),
      }
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   const ALL: Can = Can {
      bend:         true,
      show_desktop: true,
   };

   fn theme() -> Blend {
      Blend::turned(90.0, vec![(0.0, 0x10_2030), (1.0, 0x30_2010)])
   }

   #[test]
   fn a_discord_theme_gets_the_whole_glass() {
      let mut design = Design::untouched();
      design.set_behind(Behind::Discord);
      assert_eq!(design.blend(&theme()), Some(theme()));
      assert!(!design.shows_desktop(ALL));
      let pane = design.pane(ALL, &theme());
      assert_eq!(pane.sight, Sight::Hidden);
      assert_eq!(
         pane.lens.and_then(|lens| lens.picture),
         Some(theme().file())
      );
      assert_eq!(design.clone().mended(), design);
   }

   #[test]
   fn the_desktop_shines_through_from_the_start() {
      let design = Design::untouched();
      assert_eq!(
         design.preset().map(|preset| preset.name),
         Some("See Through")
      );
      let pane = design.pane(ALL, &theme());
      assert_eq!(pane.sight, Sight::Frosted);
      assert!(
         pane
            .lens
            .is_some_and(|lens| lens.picture.is_none() && lens.light > 0.9)
      );
      let old_windows = Can {
         show_desktop: false,
         ..ALL
      };
      let pane = design.pane(old_windows, &theme());
      assert_eq!(pane.sight, Sight::Hidden);
      assert!(pane.lens.is_some_and(|lens| lens.picture.is_none()));
   }

   #[test]
   fn every_look_is_recognized_by_its_name() {
      for preset in &PRESETS {
         let mut design = Design::untouched();
         design.dress_like(preset);
         assert_eq!(design.preset().map(|preset| preset.name), Some(preset.name));
         assert_eq!(design.clone().mended(), design);
      }
      let mut own = Design::untouched();
      own.corners = 3.0;
      assert!(own.preset().is_none());
   }

   #[test]
   fn liquid_glass_keeps_your_own_picture() {
      let liquid = &PRESETS[1];
      let mut design = Design::untouched();
      design.picture = Some("mine.png".to_owned());
      design.set_behind(Behind::Picture);
      assert_eq!(design.preset().map(|preset| preset.name), Some(liquid.name));
      design.dress_like(&PRESETS[2]);
      design.set_behind(Behind::Picture);
      design.dress_like(liquid);
      assert_eq!(design.behind(), Behind::Picture);
      design.dress_like(&PRESETS[0]);
      design.dress_like(liquid);
      assert_eq!(design.behind(), Behind::Wallpaper);
   }

   #[test]
   fn a_broken_file_becomes_a_usable_design() {
      let broken = Design {
         corners: f64::NAN,
         color: 900.0,
         tint: 0xFF12_3456,
         solid: vec![1.0],
         ..Design::default()
      };
      let mended = broken.mended();
      assert_eq!(mended.behind(), Behind::Blurred);
      assert_eq!([mended.corners, mended.color], [0.0, COLOR_MOST]);
      assert_eq!(mended.tint, 0x12_3456);
      assert_eq!(mended.solid, Design::untouched().solid);
      assert_eq!(mended.colors.len(), 3);
   }

   #[test]
   fn the_background_decides_what_lies_behind_the_glass() {
      let mut design = Design::untouched();
      let lens = |design: &Design| design.pane(ALL, &theme()).lens;
      design.set_behind(Behind::Wallpaper);
      assert_eq!(lens(&design).and_then(|lens| lens.picture), None);
      design.set_behind(Behind::Picture);
      assert_eq!(design.behind(), Behind::Wallpaper);
      design.picture = Some("mine.png".to_owned());
      assert_eq!(
         lens(&design).and_then(|lens| lens.picture).as_deref(),
         Some("mine.png")
      );
      design.set_behind(Behind::Color);
      design.colors = vec![0x05_070D, 1, 2];
      assert_eq!(design.blend(&theme()), Some(Blend::corners([0x05_070D; 3])));
      assert_eq!(
         design.picture_file(&theme()).as_deref(),
         Some("colors-05070d-05070d-05070d.png")
      );
      design.set_behind(Behind::Clear);
      assert!(lens(&design).is_some_and(|lens| lens.picture.is_none()));
      assert_eq!(design.pane(ALL, &theme()).sight, Sight::Clear);
   }

   #[test]
   fn without_a_lens_the_desktop_shows_through() {
      let mut design = Design::untouched();
      design.set_behind(Behind::Wallpaper);
      let pane = design.pane(Can { bend: false, ..ALL }, &theme());
      assert!(pane.lens.is_none());
      assert_eq!(pane.sight, Sight::Frosted);
   }

   #[test]
   fn a_bright_tint_is_darkened_until_text_is_readable() {
      let mut design = Design::untouched();
      design.tint = 0xFF_FFFF;
      assert_eq!(dark_enough(design.tint), 0x46_4646);
      assert!(brightness(design.raised()) < 90.0);
      assert_eq!(dark_enough(0x0B_0D16), 0x0B_0D16);
   }

   #[test]
   fn the_message_box_goes_from_clear_to_solid() {
      let mut design = Design::untouched();
      assert!(
         design
            .css()
            .contains("--channeltextarea-background: #ffffff1c;")
      );
      design.dress_like(&PRESETS[3]);
      let css = design.css();
      let field = css
         .split("--channeltextarea-background: #")
         .nth(1)
         .and_then(|rest| parsed(rest.get(..6)?));
      assert!(field.is_some_and(|field| brightness(field) < 90.0));
      design.solid[Area::MessageBox as usize] = 100.0;
      let solid = css_color(design.raised(), 1.0);
      assert!(
         design
            .css()
            .contains(&format!("--channeltextarea-background: {solid};"))
      );
   }

   #[test]
   fn text_never_shines_through_a_menu_or_a_window() {
      for preset in &PRESETS {
         let mut design = Design::untouched();
         design.dress_like(preset);
         assert!(design.solid(Area::Menus) >= 92.0 && design.solid(Area::Windows) >= 92.0);
      }
      let mut design = Design::untouched();
      design.solid = vec![0.0; 7];
      assert_eq!(design.mended().solid, [
         0.0,
         0.0,
         0.0,
         0.0,
         0.0,
         FLOAT_LEAST,
         FLOAT_LEAST
      ]);
   }

   #[test]
   fn every_color_is_set_once() {
      let css = Design::untouched().css();
      let mut names: Vec<_> = css
         .split("--")
         .skip(1)
         .filter_map(|line| line.split_once(':'))
         .map(|(name, _)| name)
         .collect();
      let all = names.len();
      names.sort_unstable();
      names.dedup();
      assert!(all > 200);
      assert_eq!(names.len(), all);
   }

   #[test]
   fn colors_are_read_as_people_type_them() {
      assert_eq!(parsed(" #1e1F22 "), Some(0x1E_1F22));
      assert_eq!([parsed("1e1f2"), parsed("#gggggg"), parsed("")], [None; 3]);
   }
}
