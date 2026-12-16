use crate::color::{
   contrast,
   hex,
   mix,
   parse,
   to_hsl,
};

const CODE_START: &str = "VELA2";
const PICTURE_MARK: char = '|';
pub const ROUND_MOST: f32 = 200.0;
pub const GAP_MOST: f32 = 24.0;
pub const EDGES_MOST: f32 = 40.0;
pub const WIDTH_LEAST: f32 = 80.0;
pub const WIDTH_MOST: f32 = 160.0;
pub const BLUR_MOST: f32 = 40.0;
pub const ZOOM_MOST: f32 = 400.0;
const FONT_LENGTH: usize = 60;
const READABLE: f32 = 4.5;
const ALMOST_BLACK: u32 = 0x00_0001;
const BLACK: u32 = 0x00_0000;
const DARK_RED: u32 = 0xB3_261E;
const LIGHT_RED: u32 = 0xF8_7E7A;
const WHITE: u32 = 0xFF_FFFF;
const AREAS: usize = 13;
const SEE_THROUGH: [&str; 3] = ["app-frame-background", "app-frame-border", "border-subtle"];
const IN_ACCENT: [&str; 14] = [
   "reaction-border-reacted-default",
   "switch-background-selected-default",
   "switch-thumb-icon-active",
   "checkbox-background-selected-default",
   "radio-background-selected-default",
   "radio-foreground-active",
   "redesign-input-control-selected",
   "progressbar-indicator-background",
   "badge-primary-background",
   "badge-primary-border",
   "activity-timebar-progress-background",
   "togglebutton-border-selected",
   "button-outline-brand-background-hover",
   "border-focus",
];
const IN_LIGHT_ACCENT: [&str; 4] = [
   "togglebutton-background-selected",
   "reaction-background-reacted-default",
   "reaction-background-reacted-hover",
   "interactive-accent-background-selected",
];
const IN_PRESSED_ACCENT: [&str; 6] = [
   "switch-background-active",
   "switch-background-selected-hover",
   "checkbox-background-active",
   "checkbox-background-selected-hover",
   "radio-background-active",
   "radio-background-selected-hover",
];
const SOLID_IN_WINDOWS: [&str; 2] = ["background-base-lowest", "background-base-lower"];
const FAINT: &str = "01";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Area {
   Frame,
   Servers,
   Channels,
   Chat,
   Members,
   Panel,
   Box,
   Menus,
   Settings,
   Profile,
   Call,
   Accent,
   Text,
}

impl Area {
   pub const ALL: [Self; AREAS] = [
      Self::Frame,
      Self::Servers,
      Self::Channels,
      Self::Chat,
      Self::Members,
      Self::Panel,
      Self::Box,
      Self::Menus,
      Self::Settings,
      Self::Profile,
      Self::Call,
      Self::Accent,
      Self::Text,
   ];

   const WITH_TEXT: [Self; 10] = [
      Self::Frame,
      Self::Servers,
      Self::Channels,
      Self::Chat,
      Self::Members,
      Self::Panel,
      Self::Box,
      Self::Menus,
      Self::Settings,
      Self::Profile,
   ];

   pub const fn key(self) -> &'static str {
      match self {
         Self::Frame => "frame",
         Self::Servers => "servers",
         Self::Channels => "channels",
         Self::Chat => "chat",
         Self::Members => "members",
         Self::Panel => "panel",
         Self::Box => "box",
         Self::Menus => "menus",
         Self::Settings => "settings",
         Self::Profile => "profile",
         Self::Call => "call",
         Self::Accent => "accent",
         Self::Text => "text",
      }
   }

   pub const fn label(self) -> &'static str {
      match self {
         Self::Frame => "Title bar and the space between areas",
         Self::Servers => "Server bar",
         Self::Channels => "Channel list",
         Self::Chat => "Chat",
         Self::Members => "Member list",
         Self::Panel => "Your panel",
         Self::Box => "Message box",
         Self::Menus => "Menus, popups and embeds",
         Self::Settings => "Settings and windows",
         Self::Profile => "Profile cards",
         Self::Call => "Calls",
         Self::Accent => "Buttons and links",
         Self::Text => "Text",
      }
   }

   pub fn from_key(key: &str) -> Option<Self> {
      Self::ALL.into_iter().find(|area| area.key() == key)
   }

   const fn index(self) -> usize {
      self as usize
   }

   pub const fn can_be_clear(self) -> bool {
      matches!(
         self,
         Self::Frame
            | Self::Servers
            | Self::Channels
            | Self::Chat
            | Self::Members
            | Self::Panel
            | Self::Box
      )
   }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Background {
   pub file:     String,
   pub strength: f32,
   pub blur:     f32,
   pub zoom:     f32,
   pub across:   f32,
   pub down:     f32,
}

impl Background {
   pub fn new(file: String) -> Self {
      Self {
         file,
         strength: 100.0,
         blur: 0.0,
         zoom: 100.0,
         across: 50.0,
         down: 50.0,
      }
   }

   fn code(&self) -> String {
      let numbers = [self.strength, self.blur, self.zoom, self.across, self.down]
         .map(|number| format!("{number:.0}"))
         .join(",");
      format!("{},{numbers}", self.file)
   }

   fn from_code(code: &str) -> Option<Self> {
      let mut parts = code.split(',');
      let file = parts.next()?.to_owned();
      let mut number = |least: f32, most: f32| {
         let value = f32::from(parts.next()?.parse::<u16>().ok()?);
         (least..=most).contains(&value).then_some(value)
      };
      let background = Self {
         file,
         strength: number(0.0, 100.0)?,
         blur: number(0.0, BLUR_MOST)?,
         zoom: number(100.0, ZOOM_MOST)?,
         across: number(0.0, 100.0)?,
         down: number(0.0, 100.0)?,
      };
      parts.next().is_none().then_some(background)
   }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Design {
   colors:             [u32; AREAS],
   solid:              [f32; AREAS],
   pub round:          f32,
   pub gap:            f32,
   pub edges:          f32,
   pub width:          f32,
   pub servers_right:  bool,
   pub channels_right: bool,
   pub members_left:   bool,
   pub panel_on_top:   bool,
   pub font:           String,
   pub background:     Option<Background>,
}

pub struct Preset {
   pub name: &'static str,
   pub by:   Option<&'static str>,
   colors:   [u32; 6],
   round:    f32,
   gap:      f32,
}

pub const PRESETS: [Preset; 19] = [
   Preset {
      name:   "Velacord Night",
      by:     None,
      colors: [0x0E_0A1A, 0x15_1024, 0x1D_1633, 0x22_1A3B, 0x8B_5CF6, 0xEC_E8F8],
      round:  120.0,
      gap:    0.0,
   },
   Preset {
      name:   "Crimson",
      by:     None,
      colors: [0x0A_0607, 0x12_0A0C, 0x1B_0E11, 0x22_1216, 0xE1_1D2E, 0xF6_ECEC],
      round:  100.0,
      gap:    0.0,
   },
   Preset {
      name:   "Black and Red, floating",
      by:     None,
      colors: [0x00_0000, 0x0D_0D0E, 0x15_1416, 0x1C_1A1D, 0xE2_012D, 0xF4_F2F3],
      round:  80.0,
      gap:    10.0,
   },
   Preset {
      name:   "Deep Sea",
      by:     None,
      colors: [0x07_1118, 0x0B_1923, 0x10_2430, 0x15_2D3B, 0x22_B8CF, 0xE3_F2F5],
      round:  140.0,
      gap:    0.0,
   },
   Preset {
      name:   "Pine",
      by:     None,
      colors: [0x0A_120D, 0x10_1B14, 0x17_261C, 0x1C_2F23, 0x3F_B86B, 0xE8_F3EB],
      round:  100.0,
      gap:    0.0,
   },
   Preset {
      name:   "Graphite",
      by:     None,
      colors: [0x11_1111, 0x18_1818, 0x20_2020, 0x28_2828, 0x7A_8CA6, 0xED_EDED],
      round:  60.0,
      gap:    0.0,
   },
   Preset {
      name:   "Paper",
      by:     None,
      colors: [0xE4_DFD5, 0xF4_F0E8, 0xEC_E7DC, 0xFF_FDF8, 0xB4_5309, 0x2B_2620],
      round:  100.0,
      gap:    0.0,
   },
   Preset {
      name:   "Tokyo Night",
      by:     Some("Dyzean"),
      colors: [0x16_161E, 0x1A_1B26, 0x17_1722, 0x1E_1E29, 0x7A_A2F7, 0xB1_BAE6],
      round:  100.0,
      gap:    0.0,
   },
   Preset {
      name:   "Midnight",
      by:     Some("refact0r"),
      colors: [0x16_181D, 0x1C_1F26, 0x23_272F, 0x23_272F, 0x46_AEC5, 0xED_F0F8],
      round:  120.0,
      gap:    12.0,
   },
   Preset {
      name:   "system24",
      by:     Some("refact0r"),
      colors: [0x14_1414, 0x1D_1D1D, 0x26_2626, 0x26_2626, 0xB5_89D6, 0xCE_CECE],
      round:  0.0,
      gap:    12.0,
   },
   Preset {
      name:   "GitHub Dark Remastered",
      by:     Some("Itz-Hyperz"),
      colors: [0x07_0A10, 0x0D_1117, 0x16_1B22, 0x16_1B22, 0x58_A6FF, 0xC9_D1D9],
      round:  80.0,
      gap:    0.0,
   },
   Preset {
      name:   "LilyPichu",
      by:     Some("NYRI4"),
      colors: [0x49_292F, 0x5E_3640, 0x3B_1D24, 0x49_292F, 0xC5_536C, 0xF8_E1E5],
      round:  140.0,
      gap:    0.0,
   },
   Preset {
      name:   "Couve",
      by:     Some("NYRI4"),
      colors: [0x1E_2337, 0x25_2A3E, 0x1B_1D31, 0x21_2332, 0x41_9E85, 0xFF_FFFF],
      round:  100.0,
      gap:    0.0,
   },
   Preset {
      name:   "Comfy",
      by:     Some("Comfy-Themes"),
      colors: [0x1E_2233, 0x23_283D, 0x19_1F2E, 0x1E_2233, 0x72_89DA, 0xFF_FFFF],
      round:  120.0,
      gap:    10.0,
   },
   Preset {
      name:   "Materialistic",
      by:     Some("booglesmcgee"),
      colors: [0x13_1313, 0x21_2121, 0x19_1919, 0x2B_2B2B, 0xB2_88E6, 0xCF_CFCF],
      round:  60.0,
      gap:    0.0,
   },
   Preset {
      name:   "Dark Matter",
      by:     Some("DiscordStyles"),
      colors: [0x0C_0E12, 0x16_1921, 0x10_1218, 0x10_1218, 0x25_ACE8, 0xDC_DDDE],
      round:  100.0,
      gap:    0.0,
   },
   Preset {
      name:   "Quiet",
      by:     Some("squee666"),
      colors: [0x12_1213, 0x19_191B, 0x12_1213, 0x19_191B, 0xCC_1444, 0xDC_DDDE],
      round:  100.0,
      gap:    0.0,
   },
   Preset {
      name:   "OperaGX",
      by:     Some("L-Ratio"),
      colors: [0x08_050E, 0x12_1019, 0x12_1019, 0x08_050E, 0xDE_4364, 0xC9_CBCE],
      round:  60.0,
      gap:    0.0,
   },
   Preset {
      name:   "Ryoku",
      by:     Some("niqqudim"),
      colors: [0x0A_0A0A, 0x11_1111, 0x1C_1C1C, 0x1C_1C1C, 0xE2_342A, 0xCD_C4BA],
      round:  40.0,
      gap:    0.0,
   },
];

impl Preset {
   pub fn label(&self) -> String {
      match self.by {
         Some(by) => format!("{}, colors by {by}", self.name),
         None => self.name.to_owned(),
      }
   }

   pub fn design(&self) -> Design {
      let [lists, chat, panel, message_box, accent, text] = self.colors;
      let floats = self.gap > 0.0;
      let bars = if floats { chat } else { lists };
      Design {
         colors:         [
            if floats { mix(lists, BLACK, 0.4) } else { lists },
            bars,
            bars,
            chat,
            chat,
            panel,
            message_box,
            mix(panel, text, 0.05),
            panel,
            panel,
            if contrast(WHITE, lists) < READABLE { text } else { lists },
            accent,
            text,
         ],
         solid:          [100.0; AREAS],
         round:          self.round,
         gap:            self.gap,
         edges:          if floats { 14.0 } else { 0.0 },
         width:          100.0,
         servers_right:  false,
         channels_right: false,
         members_left:   false,
         panel_on_top:   false,
         font:           String::new(),
         background:     None,
      }
   }
}

const fn not_black(color: u32) -> u32 {
   if color == BLACK { ALMOST_BLACK } else { color }
}

fn with_alpha(color: u32, solid: f32) -> String {
   format!("{}{:02x}", hex(not_black(color)), alpha(solid))
}

#[expect(
   clippy::cast_possible_truncation,
   clippy::cast_sign_loss,
   reason = "clamped to one byte"
)]
fn alpha(solid: f32) -> u8 {
   (solid.clamp(0.0, 100.0) * 2.55).round() as u8
}

fn set_in(field: &mut f32, value: f32, most: f32) {
   *field = value.clamp(0.0, most);
}

impl Design {
   pub const fn color(&self, area: Area) -> u32 {
      self.colors[area.index()]
   }

   pub const fn set_color(&mut self, area: Area, color: u32) {
      self.colors[area.index()] = color;
   }

   pub const fn solid(&self, area: Area) -> f32 {
      self.solid[area.index()]
   }

   pub fn set_solid(&mut self, area: Area, solid: f32) {
      if area.can_be_clear() {
         set_in(&mut self.solid[area.index()], solid, 100.0);
      }
   }

   pub fn set_round(&mut self, round: f32) {
      set_in(&mut self.round, round, ROUND_MOST);
   }

   pub fn set_gap(&mut self, gap: f32) {
      set_in(&mut self.gap, gap, GAP_MOST);
   }

   pub fn set_width(&mut self, width: f32) {
      if width.is_finite() {
         self.width = width.round().clamp(WIDTH_LEAST, WIDTH_MOST);
      }
   }

   pub fn set_edges(&mut self, edges: f32) {
      set_in(&mut self.edges, edges, EDGES_MOST);
   }

   pub fn let_picture_through(&mut self) {
      if self.solid.iter().all(|solid| *solid > 99.0) {
         for area in Area::ALL {
            self.set_solid(area, 70.0);
         }
         self.set_solid(Area::Frame, 30.0);
         self.set_solid(Area::Panel, 100.0);
      }
   }

   pub fn paint(&self, area: Area) -> u32 {
      (u32::from(alpha(self.solid(area))) << 24) | not_black(self.color(area))
   }

   pub fn light(&self) -> bool {
      to_hsl(self.color(Area::Chat)).lightness > 55.0
   }

   pub fn hard_to_read(&self) -> Option<Area> {
      let text = self.color(Area::Text);
      Area::WITH_TEXT
         .into_iter()
         .find(|area| contrast(text, self.color(*area)) < READABLE)
   }

   pub fn fix_text(&mut self) {
      let worst = |text: u32| {
         Area::WITH_TEXT
            .into_iter()
            .map(|area| contrast(text, self.color(area)))
            .fold(f32::INFINITY, f32::min)
      };
      let text = if worst(WHITE) >= worst(BLACK) {
         WHITE
      } else {
         BLACK
      };
      self.set_color(Area::Text, text);
   }

   pub fn css(&self) -> String {
      let text = self.color(Area::Text);
      let accent = self.color(Area::Accent);
      let chat = self.color(Area::Chat);
      let menus = self.color(Area::Menus);
      let settings = self.color(Area::Settings);
      let profile = self.color(Area::Profile);
      let call = self.color(Area::Call);
      let highest = mix(menus, text, 0.05);
      let card = mix(settings, text, 0.05);
      let on_profile = mix(profile, text, 0.05);
      let quiet = mix(text, chat, 0.35);
      let danger = if contrast(DARK_RED, menus) > contrast(LIGHT_RED, menus) {
         DARK_RED
      } else {
         LIGHT_RED
      };
      let lines = [
         ("background-surface-high", menus),
         ("background-surface-higher", menus),
         ("background-surface-highest", highest),
         ("modal-background", settings),
         ("modal-footer-background", settings),
         ("card-background-default", card),
         ("embed-background", card),
         ("embed-background-alternate", card),
         ("user-profile-gradient-background", profile),
         ("user-profile-container-background", profile),
         ("user-profile-overlay-background", on_profile),
         ("user-profile-toolbar-background", on_profile),
         ("user-profile-activity-toolbar-background", on_profile),
         ("voice-video-video-tile-background", call),
         ("voice-video-video-tile-blur-fallback", call),
         ("slider-indicator-background", accent),
         ("slider-track-background", mix(menus, text, 0.2)),
         ("accent-color", accent),
         ("reaction-text-reacted-default", text),
         ("text-normal", text),
         ("text-muted", quiet),
         ("input-text-default", text),
         ("input-placeholder-text-default", quiet),
         ("input-icon-default", quiet),
         ("text-feedback-critical", danger),
         ("control-critical-secondary-text-default", danger),
         ("control-critical-secondary-text-hover", danger),
         ("control-critical-secondary-text-active", danger),
         ("ui-border-color", mix(menus, text, 0.14)),
      ];
      let clear = [
         ("background-base-low", Area::Panel),
         ("chat-background-default", Area::Box),
         ("channeltextarea-background", Area::Box),
      ];
      let pressed = mix(accent, BLACK, 0.2);
      let mut css = String::from(if self.light() {
         "/* @mode light */ :root {"
      } else {
         "/* @mode dark */ :root {"
      });
      for name in SEE_THROUGH {
         css.push_str(&format!(" --{name}: #00000000;"));
      }
      for name in SOLID_IN_WINDOWS {
         css.push_str(&format!(" --{name}: {}{FAINT};", hex(settings)));
      }
      for (name, color) in lines {
         css.push_str(&format!(" --{name}: {};", hex(not_black(color))));
      }
      for name in IN_ACCENT {
         css.push_str(&format!(" --{name}: {};", hex(not_black(accent))));
      }
      for name in IN_PRESSED_ACCENT {
         css.push_str(&format!(" --{name}: {};", hex(not_black(pressed))));
      }
      for name in IN_LIGHT_ACCENT {
         css.push_str(&format!(" --{name}: {}3d;", hex(not_black(accent))));
      }
      for (name, area) in clear {
         let color = with_alpha(self.color(area), self.solid(area));
         css.push_str(&format!(" --{name}: {color};"));
      }
      css.push_str(&format!(" --radius-scale: {:.2}; }}", self.round / 100.0));
      css
   }

   pub fn code(&self) -> String {
      let colors = self.colors.map(|color| format!("{color:06X}")).join("-");
      let solid = Area::ALL
         .into_iter()
         .filter(|area| area.can_be_clear())
         .map(|area| format!("{:.0}", self.solid(area)))
         .collect::<Vec<_>>()
         .join("-");
      let sides = [
         self.servers_right,
         self.channels_right,
         self.members_left,
         self.panel_on_top,
      ]
      .map(|moved| if moved { "1" } else { "0" })
      .concat();
      format!(
         "{CODE_START}-{colors}-{solid}-{:.0}-{:.0}-{:.0}-{:.0}-{sides}-{}",
         self.round, self.gap, self.edges, self.width, self.font
      )
   }

   pub fn code_with_background(&self) -> String {
      let code = self.code();
      match &self.background {
         Some(background) => format!("{code}{PICTURE_MARK}{}", background.code()),
         None => code,
      }
   }

   pub fn from_code(code: &str) -> Option<Self> {
      let (code, background) = match code.trim().split_once(PICTURE_MARK) {
         Some((code, background)) => (code, Some(Background::from_code(background)?)),
         None => (code.trim(), None),
      };
      let mut parts = code.splitn(AREAS + 14, '-');
      if parts.next()? != CODE_START {
         return None;
      }
      let mut colors = [0; AREAS];
      for color in &mut colors {
         *color = parse(parts.next()?)?;
      }
      let mut number = |most: f32| {
         let value = f32::from(parts.next()?.parse::<u16>().ok()?);
         (value <= most).then_some(value)
      };
      let mut solid = [100.0; AREAS];
      for area in Area::ALL.into_iter().filter(|area| area.can_be_clear()) {
         solid[area.index()] = number(100.0)?;
      }
      let round = number(ROUND_MOST)?;
      let gap = number(GAP_MOST)?;
      let edges = number(EDGES_MOST)?;
      let width = number(WIDTH_MOST)?.max(WIDTH_LEAST);
      let sides = parts
         .next()?
         .chars()
         .map(|side| {
            match side {
               '0' => Some(false),
               '1' => Some(true),
               _ => None,
            }
         })
         .collect::<Option<Vec<_>>>()?;
      let [servers_right, channels_right, members_left, panel_on_top] = sides[..] else {
         return None;
      };
      let font = parts.next()?.to_owned();
      if font.chars().count() > FONT_LENGTH || font.chars().any(char::is_control) {
         return None;
      }
      Some(Self {
         colors,
         solid,
         round,
         gap,
         edges,
         width,
         servers_right,
         channels_right,
         members_left,
         panel_on_top,
         font,
         background,
      })
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   fn preset(name: &str) -> Design {
      PRESETS
         .iter()
         .find(|preset| preset.name == name)
         .map(Preset::design)
         .unwrap_or_else(|| panic!("{name} is gone"))
   }

   #[test]
   fn every_preset_can_be_read_and_shared() {
      for preset in &PRESETS {
         let design = preset.design();
         assert_eq!(design.hard_to_read(), None, "{}", preset.name);
         assert_eq!(Design::from_code(&design.code()), Some(design), "{}", preset.name);
      }
   }

   #[test]
   fn everything_comes_back_from_a_code() {
      let mut design = preset("Crimson");
      design.set_solid(Area::Chat, 40.0);
      design.set_gap(12.0);
      design.set_edges(18.0);
      design.set_width(130.0);
      design.servers_right = true;
      design.members_left = true;
      design.panel_on_top = true;
      design.font = "Semi-Bold Sans".to_owned();
      design.background = Some(Background {
         blur: 12.0,
         zoom: 150.0,
         ..Background::new("background-0a1b2c3d.jpg".to_owned())
      });
      assert_eq!(Design::from_code(&design.code_with_background()), Some(design.clone()));
      let shared = Design::from_code(&design.code());
      assert_eq!(shared.and_then(|shared| shared.background), None);
   }

   #[test]
   fn broken_codes_are_refused() {
      let good = preset("Velacord Night").code();
      for wrong in [
         String::new(),
         "VELA2".to_owned(),
         good.replace("VELA2", "VELA9"),
         good.replace("-120-", "-900-"),
         good.replace("8B5CF6", "8B5CFG"),
         good.replace("-0000-", "-000-"),
         good.replace("-0000-", "-0020-"),
         format!("{good}|"),
         format!("{good}|a.jpg,100,0,100,50"),
         format!("{good}|a.jpg,100,0,50,50,50"),
      ] {
         assert_eq!(Design::from_code(&wrong), None, "{wrong}");
      }
   }

   #[test]
   fn unreadable_text_is_found_and_fixed() {
      let mut design = preset("Velacord Night");
      design.set_color(Area::Text, design.color(Area::Chat));
      assert!(design.hard_to_read().is_some());
      design.fix_text();
      assert_eq!(design.hard_to_read(), None);
   }

   #[test]
   fn only_areas_that_can_be_clear_change() {
      let mut design = preset("Crimson");
      design.set_solid(Area::Menus, 10.0);
      design.set_solid(Area::Chat, 0.0);
      assert_eq!(design.paint(Area::Menus) >> 24, 0xFF);
      assert_eq!(design.paint(Area::Chat) >> 24, 0);
   }

   #[test]
   fn light_designs_ask_for_the_light_mode() {
      assert!(preset("Paper").css().contains("@mode light"));
      let crimson = preset("Crimson").css();
      assert!(crimson.contains("@mode dark"));
      assert!(crimson.contains("--radius-scale: 1.00;"));
   }
}
