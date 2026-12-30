use crate::{
   color::{
      contrast,
      hex,
      mix,
      parse,
      to_hsl,
   },
   layout::{
      self,
      Part,
      Piece,
      Position,
   },
   on_light::OnLight,
};

const CODE_START: &str = "VELA2";
const NOT_OWN: &str = "x";
const BOARD_MARK: char = '+';
const PICTURE_MARK: char = '|';
const LAYOUT_MARK: char = '=';
pub const ROUND_MOST: f32 = 200.0;
const ROUND_USUAL: f32 = 100.0;
pub const GAP_MOST: f32 = 24.0;
pub const EDGES_MOST: f32 = 40.0;
pub const WIDTH_LEAST: f32 = 80.0;
pub const WIDTH_MOST: f32 = 160.0;
pub const BLUR_MOST: f32 = 40.0;
pub const ZOOM_MOST: f32 = 400.0;
pub const ICONS_LEAST: f32 = 60.0;
pub const ICONS_MOST: f32 = 200.0;
pub const ICONS_USUAL: f32 = 100.0;
pub const SPACING_MOST: f32 = 60.0;
pub const SPACING_USUAL: f32 = 10.0;
const FONT_LENGTH: usize = 60;
const READABLE: f32 = 4.5;
const ALMOST_BLACK: u32 = 0x00_0001;
const BLACK: u32 = 0x00_0000;
const DARK_RED: u32 = 0xB3_261E;
const LIGHT_RED: u32 = 0xF8_7E7A;
const WHITE: u32 = 0xFF_FFFF;
const AREAS: usize = 14;
const IN_CODE: usize = AREAS - 1;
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
const PAGE: &str = "background-base-lower";
const CARDS: &str = "background-base-low";
const FAINT: &str = "01";
const NEARLY_SOLID: &str = "fe";
const OVER_GRADIENT: &str = "velacord-over-gradient";
const SOUNDBOARD: &str = "velacord-soundboard";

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
   Soundboard,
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
      Self::Soundboard,
      Self::Accent,
      Self::Text,
   ];

   const BEHIND_WINDOWS: [Self; 5] = [
      Self::Frame,
      Self::Servers,
      Self::Channels,
      Self::Chat,
      Self::Members,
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
         Self::Soundboard => "soundboard",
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
         Self::Soundboard => "Soundboard",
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
            | Self::Call
            | Self::Soundboard
      )
   }

   const fn solid_in_list(self) -> bool {
      self.can_be_clear() && !matches!(self, Self::Call | Self::Soundboard)
   }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
   Left,
   Right,
   Top,
   Bottom,
}

impl Place {
   pub const ALL: [Self; 4] = [Self::Left, Self::Right, Self::Top, Self::Bottom];

   pub const fn key(self) -> &'static str {
      match self {
         Self::Left => "left",
         Self::Right => "right",
         Self::Top => "top",
         Self::Bottom => "bottom",
      }
   }

   pub const fn label(self) -> &'static str {
      match self {
         Self::Left => "Left",
         Self::Right => "Right",
         Self::Top => "Top",
         Self::Bottom => "Bottom",
      }
   }

   pub fn from_key(key: &str) -> Option<Self> {
      Self::ALL.into_iter().find(|place| place.key() == key)
   }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
   Discord,
   Plus,
   Compass,
}

impl Button {
   pub const ALL: [Self; 3] = [Self::Discord, Self::Plus, Self::Compass];

   const fn token(self) -> &'static str {
      match self {
         Self::Discord => "velacord-discord-button",
         Self::Plus => "velacord-plus-button",
         Self::Compass => "velacord-compass-button",
      }
   }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Servers {
   pub place:    Place,
   pub icons:    f32,
   pub spacing:  f32,
   pub round:    bool,
   pub centered: bool,
   pub search:   bool,
   bare:         [bool; Button::ALL.len()],
}

impl Servers {
   pub const USUAL: Self = Self {
      place:    Place::Left,
      icons:    ICONS_USUAL,
      spacing:  SPACING_USUAL,
      round:    false,
      centered: false,
      search:   false,
      bare:     [false; Button::ALL.len()],
   };
   const WIDE: Self = Self {
      place:    Place::Bottom,
      icons:    110.0,
      spacing:  14.0,
      round:    true,
      centered: false,
      search:   true,
      bare:     [false; Button::ALL.len()],
   };

   pub fn use_icons(&mut self, icons: f32) {
      if icons.is_finite() {
         self.icons = icons.round().clamp(ICONS_LEAST, ICONS_MOST);
      }
   }

   pub fn set_spacing(&mut self, spacing: f32) {
      if spacing.is_finite() {
         self.spacing = spacing.round().clamp(0.0, SPACING_MOST);
      }
   }

   pub const fn is_bare(&self, button: Button) -> bool {
      self.bare[button as usize]
   }

   pub const fn set_bare(&mut self, button: Button, bare: bool) {
      self.bare[button as usize] = bare;
   }

   fn code(self) -> String {
      let same = Self {
         place: self.place,
         ..Self::USUAL
      };
      if self == same {
         return String::new();
      }
      let bare = Button::ALL
         .into_iter()
         .filter(|button| self.is_bare(*button))
         .fold(0, |bare, button| bare | 1_u8 << button as u8);
      format!(
         ".{:.0}.{:.0}.{}{}{}",
         self.icons,
         self.spacing,
         u8::from(self.round),
         u8::from(self.centered),
         match (self.search, bare) {
            (false, 0) => String::new(),
            (true, 0) => "1".to_owned(),
            (search, bare) => format!("{}{bare}", u8::from(search)),
         }
      )
   }

   fn from_code(place: Place, code: &str) -> Option<Self> {
      let mut parts = code.split('.');
      if parts.next()? != "" {
         return None;
      }
      let mut number = |least: f32, most: f32| {
         let value = f32::from(parts.next()?.parse::<u16>().ok()?);
         (least..=most).contains(&value).then_some(value)
      };
      let icons = number(ICONS_LEAST, ICONS_MOST)?;
      let spacing = number(0.0, SPACING_MOST)?;
      let switches = parts.next()?;
      let (switches, more) = switches.split_at_checked(2)?;
      let (search, bare) = match more {
         "" => (false, 0),
         "1" => (true, 0),
         more => {
            let bare = more.strip_prefix(['0', '1'])?.parse::<u8>().ok()?;
            if more.len() != 2 || !(1..1 << Button::ALL.len()).contains(&bare) {
               return None;
            }
            (more.starts_with('1'), bare)
         },
      };
      let (round, centered) = match switches {
         "00" => (false, false),
         "01" => (false, true),
         "10" => (true, false),
         "11" => (true, true),
         _ => return None,
      };
      parts.next().is_none().then_some(Self {
         place,
         icons,
         spacing,
         round,
         centered,
         search,
         bare: Button::ALL.map(|button| bare & 1 << button as u8 != 0),
      })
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

   pub fn code(&self) -> String {
      let numbers = [self.strength, self.blur, self.zoom, self.across, self.down]
         .map(|number| format!("{number:.0}"))
         .join(",");
      format!("{},{numbers}", self.file)
   }

   pub fn from_code(code: &str) -> Option<Self> {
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
   own:                [bool; AREAS],
   colors:             [u32; AREAS],
   solid:              [f32; AREAS],
   pub round:          f32,
   pub gap:            f32,
   pub edges:          f32,
   pub width:          f32,
   pub servers:        Servers,
   pub channels_right: bool,
   pub members_left:   bool,
   pub panel_on_top:   bool,
   pub font:           String,
   pub background:     Option<Background>,
   pub pieces:         Vec<Piece>,
}

pub struct Preset {
   pub name: &'static str,
   pub by:   Option<&'static str>,
   colors:   [u32; 6],
   round:    f32,
   gap:      f32,
   wide:     bool,
}

const DISCORD: Preset = Preset {
   name:   "Discord",
   by:     None,
   colors: [
      0x12_1214, 0x1A_1A1E, 0x20_2024, 0x22_2327, 0x58_65F2, 0xEF_EFF0,
   ],
   round:  ROUND_USUAL,
   gap:    0.0,
   wide:   false,
};

pub const PRESETS: [Preset; 20] = [
   Preset {
      name:   "Velacord Night",
      by:     None,
      colors: [
         0x0E_0A1A, 0x15_1024, 0x1D_1633, 0x22_1A3B, 0x8B_5CF6, 0xEC_E8F8,
      ],
      round:  120.0,
      gap:    0.0,
      wide:   false,
   },
   Preset {
      name:   "Bottom Bar, made for your own picture",
      by:     None,
      colors: [
         0x0B_0C10, 0x12_141A, 0x1B_1E27, 0x1B_1E27, 0x5B_8CFF, 0xF2_F4F8,
      ],
      round:  120.0,
      gap:    0.0,
      wide:   true,
   },
   Preset {
      name:   "Crimson",
      by:     None,
      colors: [
         0x0A_0607, 0x12_0A0C, 0x1B_0E11, 0x22_1216, 0xE1_1D2E, 0xF6_ECEC,
      ],
      round:  100.0,
      gap:    0.0,
      wide:   false,
   },
   Preset {
      name:   "Black and Red, floating",
      by:     None,
      colors: [
         0x00_0000, 0x0D_0D0E, 0x15_1416, 0x1C_1A1D, 0xE2_012D, 0xF4_F2F3,
      ],
      round:  80.0,
      gap:    10.0,
      wide:   false,
   },
   Preset {
      name:   "Deep Sea",
      by:     None,
      colors: [
         0x07_1118, 0x0B_1923, 0x10_2430, 0x15_2D3B, 0x22_B8CF, 0xE3_F2F5,
      ],
      round:  140.0,
      gap:    0.0,
      wide:   false,
   },
   Preset {
      name:   "Pine",
      by:     None,
      colors: [
         0x0A_120D, 0x10_1B14, 0x17_261C, 0x1C_2F23, 0x3F_B86B, 0xE8_F3EB,
      ],
      round:  100.0,
      gap:    0.0,
      wide:   false,
   },
   Preset {
      name:   "Graphite",
      by:     None,
      colors: [
         0x11_1111, 0x18_1818, 0x20_2020, 0x28_2828, 0x7A_8CA6, 0xED_EDED,
      ],
      round:  60.0,
      gap:    0.0,
      wide:   false,
   },
   Preset {
      name:   "Paper",
      by:     None,
      colors: [
         0xE4_DFD5, 0xF4_F0E8, 0xEC_E7DC, 0xFF_FDF8, 0xB4_5309, 0x2B_2620,
      ],
      round:  100.0,
      gap:    0.0,
      wide:   false,
   },
   Preset {
      name:   "Tokyo Night",
      by:     Some("Dyzean"),
      colors: [
         0x16_161E, 0x1A_1B26, 0x17_1722, 0x1E_1E29, 0x7A_A2F7, 0xB1_BAE6,
      ],
      round:  100.0,
      gap:    0.0,
      wide:   false,
   },
   Preset {
      name:   "Midnight",
      by:     Some("refact0r"),
      colors: [
         0x16_181D, 0x1C_1F26, 0x23_272F, 0x23_272F, 0x46_AEC5, 0xED_F0F8,
      ],
      round:  120.0,
      gap:    12.0,
      wide:   false,
   },
   Preset {
      name:   "system24",
      by:     Some("refact0r"),
      colors: [
         0x14_1414, 0x1D_1D1D, 0x26_2626, 0x26_2626, 0xB5_89D6, 0xCE_CECE,
      ],
      round:  0.0,
      gap:    12.0,
      wide:   false,
   },
   Preset {
      name:   "GitHub Dark Remastered",
      by:     Some("Itz-Hyperz"),
      colors: [
         0x07_0A10, 0x0D_1117, 0x16_1B22, 0x16_1B22, 0x58_A6FF, 0xC9_D1D9,
      ],
      round:  80.0,
      gap:    0.0,
      wide:   false,
   },
   Preset {
      name:   "LilyPichu",
      by:     Some("NYRI4"),
      colors: [
         0x49_292F, 0x5E_3640, 0x3B_1D24, 0x49_292F, 0xC5_536C, 0xF8_E1E5,
      ],
      round:  140.0,
      gap:    0.0,
      wide:   false,
   },
   Preset {
      name:   "Couve",
      by:     Some("NYRI4"),
      colors: [
         0x1E_2337, 0x25_2A3E, 0x1B_1D31, 0x21_2332, 0x41_9E85, 0xFF_FFFF,
      ],
      round:  100.0,
      gap:    0.0,
      wide:   false,
   },
   Preset {
      name:   "Comfy",
      by:     Some("Comfy-Themes"),
      colors: [
         0x1E_2233, 0x23_283D, 0x19_1F2E, 0x1E_2233, 0x72_89DA, 0xFF_FFFF,
      ],
      round:  120.0,
      gap:    10.0,
      wide:   false,
   },
   Preset {
      name:   "Materialistic",
      by:     Some("booglesmcgee"),
      colors: [
         0x13_1313, 0x21_2121, 0x19_1919, 0x2B_2B2B, 0xB2_88E6, 0xCF_CFCF,
      ],
      round:  60.0,
      gap:    0.0,
      wide:   false,
   },
   Preset {
      name:   "Dark Matter",
      by:     Some("DiscordStyles"),
      colors: [
         0x0C_0E12, 0x16_1921, 0x10_1218, 0x10_1218, 0x25_ACE8, 0xDC_DDDE,
      ],
      round:  100.0,
      gap:    0.0,
      wide:   false,
   },
   Preset {
      name:   "Quiet",
      by:     Some("squee666"),
      colors: [
         0x12_1213, 0x19_191B, 0x12_1213, 0x19_191B, 0xCC_1444, 0xDC_DDDE,
      ],
      round:  100.0,
      gap:    0.0,
      wide:   false,
   },
   Preset {
      name:   "OperaGX",
      by:     Some("L-Ratio"),
      colors: [
         0x08_050E, 0x12_1019, 0x12_1019, 0x08_050E, 0xDE_4364, 0xC9_CBCE,
      ],
      round:  60.0,
      gap:    0.0,
      wide:   false,
   },
   Preset {
      name:   "Ryoku",
      by:     Some("niqqudim"),
      colors: [
         0x0A_0A0A, 0x11_1111, 0x1C_1C1C, 0x1C_1C1C, 0xE2_342A, 0xCD_C4BA,
      ],
      round:  40.0,
      gap:    0.0,
      wide:   false,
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
      let design = Design {
         own:            Area::ALL.map(|area| area != Area::Soundboard),
         colors:         [
            if floats {
               mix(lists, BLACK, 0.4)
            } else {
               lists
            },
            bars,
            bars,
            chat,
            chat,
            panel,
            message_box,
            mix(panel, text, 0.05),
            panel,
            panel,
            if contrast(WHITE, lists) < READABLE {
               text
            } else {
               lists
            },
            BLACK,
            accent,
            text,
         ],
         solid:          [100.0; AREAS],
         round:          self.round,
         gap:            self.gap,
         edges:          if floats { 14.0 } else { 0.0 },
         width:          100.0,
         servers:        Servers::USUAL,
         channels_right: false,
         members_left:   false,
         panel_on_top:   false,
         font:           String::new(),
         background:     None,
         pieces:         Vec::new(),
      };
      if self.wide { design.wide() } else { design }
   }
}

const fn not_black(color: u32) -> u32 {
   if color == BLACK { ALMOST_BLACK } else { color }
}

const fn one_step_off(color: u32) -> u32 {
   let mut moved = 0;
   let mut shift = 0;
   while shift < 24 {
      let part = color >> shift & 0xFF;
      moved |= if part < 0xFE { part + 2 } else { part - 2 } << shift;
      shift += 8;
   }
   moved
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
   pub fn stock() -> Self {
      Self {
         own: [false; AREAS],
         ..DISCORD.design()
      }
   }

   pub fn changes_nothing(&self) -> bool {
      *self == Self::stock()
   }

   pub fn paints(&self) -> bool {
      self.own.contains(&true) || self.gap > 0.0 || self.edges > 0.0
   }

   const fn is_own(&self, area: Area) -> bool {
      self.own[area.index()]
   }

   const fn take(&mut self, area: Area) {
      self.colors[area.index()] = self.color(area);
      self.own[area.index()] = true;
   }

   fn owns_behind_windows(&self) -> bool {
      Area::BEHIND_WINDOWS
         .into_iter()
         .all(|area| self.is_own(area))
   }

   pub fn dress_like(&mut self, preset: &Preset) {
      let mut fresh = preset.design();
      fresh.width = self.width;
      fresh.channels_right = self.channels_right;
      fresh.members_left = self.members_left;
      fresh.font.clone_from(&self.font);
      fresh.background = self.background.take();
      fresh.pieces = std::mem::take(&mut self.pieces);
      if preset.wide {
         for part in [Part::Servers, Part::Panel] {
            fresh.change_piece(part, |piece| piece.position = Position::Usual);
         }
      } else {
         if self.servers != Servers::WIDE {
            fresh.servers = self.servers;
            fresh.panel_on_top = self.panel_on_top;
         }
         if fresh.background.is_some() {
            fresh.let_picture_through(None);
         }
      }
      for part in Part::ALL {
         if fresh.piece(part).picture.is_some() {
            fresh.let_picture_through(Some(part));
         }
      }
      *self = fresh;
   }

   pub fn servers_place(&self) -> Place {
      match self.piece(Part::Servers).position {
         Position::Docked { edge, .. } => edge,
         _ => self.servers.place,
      }
   }

   fn wide(mut self) -> Self {
      self.servers = Servers::WIDE;
      self.panel_on_top = true;
      for area in [
         Area::Servers,
         Area::Channels,
         Area::Chat,
         Area::Members,
         Area::Panel,
      ] {
         self.set_solid(area, 0.0);
      }
      self.set_solid(Area::Box, 60.0);
      self
   }

   pub fn piece(&self, part: Part) -> Piece {
      self
         .pieces
         .iter()
         .find(|piece| piece.part == part)
         .cloned()
         .unwrap_or_else(|| Piece::new(part))
   }

   pub fn change_piece(&mut self, part: Part, change: impl FnOnce(&mut Piece)) {
      let before = self.piece(part);
      let mut piece = before.clone();
      change(&mut piece);
      let piece = piece.tidied();
      let back = piece.position == Position::Usual && before.position != Position::Usual;
      if back {
         self.pieces.retain(|known| known.part != part);
      }
      if let Some(known) = self.pieces.iter_mut().find(|known| known.part == part) {
         *known = piece;
      } else if !piece.changes_nothing() {
         let at = self
            .pieces
            .iter()
            .rposition(|known| known.part.rank() < part.rank())
            .map_or(0, |index| index + 1);
         self.pieces.insert(at, piece);
      }
      self.pieces = layout::tidied(std::mem::take(&mut self.pieces));
   }

   pub fn set_pieces(&mut self, pieces: Vec<Piece>) {
      self.pieces = layout::tidied(pieces);
   }

   pub fn picture(&self, part: Option<Part>) -> Option<Background> {
      match part {
         Some(part) => self.piece(part).picture,
         None => self.background.clone(),
      }
   }

   pub fn set_picture(&mut self, part: Option<Part>, picture: Option<Background>) {
      match part {
         Some(part) => self.change_piece(part, |piece| piece.picture = picture),
         None => self.background = picture,
      }
   }

   pub fn keep_pictures_of(&mut self, other: &Self) {
      self.background.clone_from(&other.background);
      for part in Part::ALL {
         self.set_picture(Some(part), other.picture(Some(part)));
      }
   }

   pub fn picture_files(&self) -> Vec<String> {
      let mut files = self
         .background
         .iter()
         .chain(
            self
               .pieces
               .iter()
               .filter_map(|piece| piece.picture.as_ref()),
         )
         .map(|picture| picture.file.clone())
         .collect::<Vec<_>>();
      files.sort_unstable();
      files.dedup();
      files
   }

   pub fn rename_pictures(&mut self, names: &[(String, String)]) {
      let renamed = |picture: &Background| {
         let (_, file) = names.iter().find(|(old, _)| *old == picture.file)?;
         Some(Background {
            file: file.clone(),
            ..picture.clone()
         })
      };
      self.background = self.background.as_ref().and_then(renamed);
      for piece in &mut self.pieces {
         piece.picture = piece.picture.as_ref().and_then(renamed);
      }
      self.pieces = layout::tidied(std::mem::take(&mut self.pieces));
   }

   pub const fn color(&self, area: Area) -> u32 {
      if matches!(area, Area::Soundboard) && !self.is_own(area) {
         return self.colors[Area::Call.index()];
      }
      self.colors[area.index()]
   }

   pub fn set_color(&mut self, area: Area, color: u32) {
      self.take(area);
      self.colors[area.index()] = color;
   }

   pub const fn solid(&self, area: Area) -> f32 {
      self.solid[area.index()]
   }

   pub fn set_solid(&mut self, area: Area, solid: f32) {
      if area.can_be_clear() {
         self.take(area);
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

   pub fn let_picture_through(&mut self, part: Option<Part>) {
      let see_through = |design: &mut Self, area: Area, solid: f32| {
         if design.solid(area) > 99.0 {
            design.set_solid(area, solid);
         }
      };
      let Some(part) = part else {
         let untouched = Area::ALL
            .into_iter()
            .filter(|area| area.can_be_clear() && !matches!(area, Area::Frame | Area::Soundboard))
            .all(|area| self.solid(area) > 99.0);
         if untouched {
            for area in [
               Area::Servers,
               Area::Channels,
               Area::Chat,
               Area::Members,
               Area::Box,
            ] {
               self.set_solid(area, 70.0);
            }
         }
         see_through(self, Area::Frame, 30.0);
         for area in Area::BEHIND_WINDOWS {
            self.take(area);
         }
         self.take(Area::Settings);
         return;
      };
      let area = match part {
         Part::Servers => Area::Servers,
         Part::Channels => Area::Channels,
         Part::Chat => Area::Chat,
         Part::Members => Area::Members,
         Part::Panel => Area::Panel,
         Part::TitleBar => Area::Frame,
         Part::MessageBox => Area::Box,
      };
      see_through(self, area, 60.0);
   }

   pub fn paint(&self, area: Area) -> u32 {
      if !self.is_own(area) {
         return 0;
      }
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

   pub fn mend_text(&mut self) {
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

   fn covers_everything(&self) -> bool {
      self.background.is_none()
         && self.pieces.iter().all(|piece| piece.picture.is_none())
         && self.gap <= 0.0
         && self.edges <= 0.0
         && self.solid(Area::Chat) >= 100.0
   }

   pub fn css(&self) -> Option<String> {
      let usual = (self.round - ROUND_USUAL).abs() < 0.5;
      if usual && !self.own.contains(&true) && !self.servers.bare.contains(&true) {
         return None;
      }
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
         (Area::Menus, "background-surface-high", menus),
         (
            Area::Menus,
            "background-surface-higher",
            one_step_off(menus),
         ),
         (Area::Menus, "background-surface-highest", highest),
         (Area::Settings, "modal-background", settings),
         (Area::Settings, "modal-footer-background", settings),
         (Area::Settings, "card-background-default", card),
         (Area::Settings, "embed-background", card),
         (Area::Settings, "embed-background-alternate", card),
         (Area::Profile, "user-profile-gradient-background", profile),
         (Area::Profile, "user-profile-container-background", profile),
         (Area::Profile, "user-profile-overlay-background", on_profile),
         (Area::Profile, "user-profile-toolbar-background", on_profile),
         (
            Area::Profile,
            "user-profile-activity-toolbar-background",
            on_profile,
         ),
         (Area::Call, "voice-video-video-tile-background", call),
         (Area::Call, "voice-video-video-tile-blur-fallback", call),
         (Area::Accent, "slider-indicator-background", accent),
         (
            Area::Menus,
            "slider-track-background",
            mix(menus, text, 0.2),
         ),
         (Area::Accent, "accent-color", accent),
         (Area::Text, "reaction-text-reacted-default", text),
         (Area::Text, "text-normal", text),
         (Area::Text, "text-muted", quiet),
         (Area::Text, "input-text-default", text),
         (Area::Text, "input-placeholder-text-default", quiet),
         (Area::Text, "input-icon-default", quiet),
         (Area::Menus, "text-feedback-critical", danger),
         (
            Area::Menus,
            "control-critical-secondary-text-default",
            danger,
         ),
         (Area::Menus, "control-critical-secondary-text-hover", danger),
         (
            Area::Menus,
            "control-critical-secondary-text-active",
            danger,
         ),
      ];
      let clear = [
         (CARDS, Area::Panel),
         ("chat-background-default", Area::Box),
         ("channeltextarea-background", Area::Box),
      ];
      let pressed = mix(accent, BLACK, 0.2);
      let mut css = String::from(
         match (
            self.is_own(Area::Chat) && self.is_own(Area::Text),
            self.light(),
         ) {
            (false, _) => ":root {",
            (true, true) => "/* @mode light */ :root {",
            (true, false) => "/* @mode dark */ :root {",
         },
      );
      if !self.is_own(Area::Frame) {
         css.push_str(&format!(" --{OVER_GRADIENT}: #000000;"));
      }
      for button in Button::ALL
         .into_iter()
         .filter(|button| self.servers.is_bare(*button))
      {
         css.push_str(&format!(" --{}: #00000000;", button.token()));
      }
      if self.light() && self.is_own(Area::Chat) && self.is_own(Area::Text) {
         let [text, quiet, page, raised] =
            [text, quiet, chat, card].map(|color| hex(not_black(color)));
         let rest = OnLight {
            text:   &text,
            quiet:  &quiet,
            page:   &page,
            raised: &raised,
         };
         css.push_str(&rest.css());
      }
      let mut add = |area: Area, name: &str, color: String| {
         if self.is_own(area) {
            css.push_str(&format!(" --{name}: {color};"));
         }
      };
      for name in SEE_THROUGH {
         add(Area::Frame, name, "#00000000".to_owned());
      }
      for name in SOLID_IN_WINDOWS
         .into_iter()
         .filter(|_| self.owns_behind_windows())
      {
         let color = if name == PAGE && self.covers_everything() {
            format!("{}{NEARLY_SOLID}", hex(chat))
         } else {
            format!("{}{FAINT}", hex(settings))
         };
         add(Area::Settings, name, color);
      }
      for (area, name, color) in lines {
         add(area, name, hex(not_black(color)));
      }
      if self.owns_behind_windows() {
         add(
            Area::Menus,
            "ui-border-color",
            hex(not_black(mix(menus, text, 0.14))),
         );
      }
      for name in IN_ACCENT {
         add(Area::Accent, name, hex(not_black(accent)));
      }
      for name in IN_PRESSED_ACCENT {
         add(Area::Accent, name, hex(not_black(pressed)));
      }
      for name in IN_LIGHT_ACCENT {
         add(Area::Accent, name, format!("{}3d", hex(not_black(accent))));
      }
      for (name, area) in clear {
         add(area, name, with_alpha(self.color(area), self.solid(area)));
      }
      add(
         Area::Soundboard,
         SOUNDBOARD,
         with_alpha(self.color(Area::Soundboard), self.solid(Area::Soundboard)),
      );
      if self.is_own(Area::Chat) && !self.is_own(Area::Panel) && self.solid(Area::Chat) < 100.0 {
         let cards = with_alpha(self.color(Area::Panel), self.solid(Area::Chat));
         css.push_str(&format!(" --{CARDS}: {cards};"));
      }
      css.push_str(&format!(" --radius-scale: {:.2}; }}", self.round / 100.0));
      Some(css)
   }

   pub fn code(&self) -> String {
      self.with_layout(false)
   }

   fn with_layout(&self, pictures: bool) -> String {
      let code = self.base_code();
      let layout = layout::code(&self.pieces, pictures);
      if layout.is_empty() {
         code
      } else {
         format!("{code}{PICTURE_MARK}{LAYOUT_MARK}{layout}")
      }
   }

   fn base_code(&self) -> String {
      let color = |area: Area| {
         if self.is_own(area) && !area.solid_in_list() && self.solid(area) < 100.0 {
            format!("{:06X}{:02X}", self.color(area), alpha(self.solid(area)))
         } else if self.is_own(area) {
            format!("{:06X}", self.color(area))
         } else {
            NOT_OWN.to_owned()
         }
      };
      let colors = Area::ALL
         .into_iter()
         .filter(|area| *area != Area::Soundboard)
         .map(|area| {
            if area == Area::Call && self.is_own(Area::Soundboard) {
               format!("{}{BOARD_MARK}{}", color(area), color(Area::Soundboard))
            } else {
               color(area)
            }
         })
         .collect::<Vec<_>>()
         .join("-");
      let solid = Area::ALL
         .into_iter()
         .filter(|area| area.solid_in_list())
         .map(|area| format!("{:.0}", self.solid(area)))
         .collect::<Vec<_>>()
         .join("-");
      let place = Place::ALL
         .iter()
         .position(|place| *place == self.servers.place)
         .unwrap_or(0);
      let sides = [self.channels_right, self.members_left, self.panel_on_top]
         .map(|moved| if moved { "1" } else { "0" })
         .concat();
      let bar = self.servers.code();
      format!(
         "{CODE_START}-{colors}-{solid}-{:.0}-{:.0}-{:.0}-{:.0}-{place}{sides}{bar}-{}",
         self.round, self.gap, self.edges, self.width, self.font
      )
   }

   pub fn code_with_background(&self) -> String {
      let code = self.with_layout(true);
      match &self.background {
         Some(background) => format!("{code}{PICTURE_MARK}{}", background.code()),
         None => code,
      }
   }

   pub fn from_code(code: &str) -> Option<Self> {
      let mut sections = code.trim().split(PICTURE_MARK).peekable();
      let code = sections.next()?;
      let pieces = match sections.next_if(|section| section.starts_with(LAYOUT_MARK)) {
         Some(section) => layout::from_code(&section[LAYOUT_MARK.len_utf8()..])?,
         None => Vec::new(),
      };
      let background = match sections.next() {
         Some(background) => Some(Background::from_code(background)?),
         None => None,
      };
      if sections.next().is_some() {
         return None;
      }
      let mut parts = code.splitn(IN_CODE + 14, '-');
      if parts.next()? != CODE_START {
         return None;
      }
      let Self {
         mut own,
         mut colors,
         mut solid,
         ..
      } = Self::stock();
      let mut read = |area: Area, part: &str| {
         if part == NOT_OWN {
            return Some(());
         }
         let at = area.index();
         own[at] = true;
         if !area.solid_in_list() && area.can_be_clear() && part.len() == 8 {
            colors[at] = parse(part.get(..6)?)?;
            let alpha = u8::from_str_radix(part.get(6..)?, 16).ok()?;
            solid[at] = (f32::from(alpha) / 2.55).round();
         } else {
            colors[at] = parse(part)?;
         }
         Some(())
      };
      for area in Area::ALL
         .into_iter()
         .filter(|area| *area != Area::Soundboard)
      {
         let part = parts.next()?;
         match part.split_once(BOARD_MARK).filter(|_| area == Area::Call) {
            Some((call, board)) if board != NOT_OWN => {
               read(area, call)?;
               read(Area::Soundboard, board)?;
            },
            _ => read(area, part)?,
         }
      }
      let mut number = |most: f32| {
         let value = f32::from(parts.next()?.parse::<u16>().ok()?);
         (value <= most).then_some(value)
      };
      for area in Area::ALL.into_iter().filter(|area| area.solid_in_list()) {
         solid[area.index()] = number(100.0)?;
      }
      let round = number(ROUND_MOST)?;
      let gap = number(GAP_MOST)?;
      let edges = number(EDGES_MOST)?;
      let width = number(WIDTH_MOST)?.max(WIDTH_LEAST);
      let places = parts.next()?;
      let (sides, bar) = places.split_at_checked(4)?;
      let place = match sides.get(..1)? {
         "0" => Place::Left,
         "1" => Place::Right,
         "2" => Place::Top,
         "3" => Place::Bottom,
         _ => return None,
      };
      let servers = if bar.is_empty() {
         Servers {
            place,
            ..Servers::USUAL
         }
      } else {
         Servers::from_code(place, bar)?
      };
      let sides = sides[1..]
         .chars()
         .map(|side| {
            match side {
               '0' => Some(false),
               '1' => Some(true),
               _ => None,
            }
         })
         .collect::<Option<Vec<_>>>()?;
      let [channels_right, members_left, panel_on_top] = sides[..] else {
         return None;
      };
      let font = parts.next()?.to_owned();
      if font.chars().count() > FONT_LENGTH || font.chars().any(char::is_control) {
         return None;
      }
      Some(Self {
         own,
         colors,
         solid,
         round,
         gap,
         edges,
         width,
         servers,
         channels_right,
         members_left,
         panel_on_top,
         font,
         background,
         pieces,
      })
   }
}

#[cfg(test)]
mod tests {
   use super::*;
   use crate::layout::Hold;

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
         assert_eq!(
            Design::from_code(&design.code()),
            Some(design),
            "{}",
            preset.name
         );
      }
   }

   #[test]
   fn everything_comes_back_from_a_code() {
      let mut design = preset("Crimson");
      design.set_solid(Area::Chat, 40.0);
      design.set_gap(12.0);
      design.set_edges(18.0);
      design.set_width(130.0);
      design.servers = Servers {
         place:    Place::Bottom,
         icons:    130.0,
         spacing:  8.0,
         round:    true,
         centered: true,
         search:   true,
         bare:     [true, false, true],
      };
      design.members_left = true;
      design.panel_on_top = true;
      design.font = "Semi-Bold Sans".to_owned();
      design.background = Some(Background {
         blur: 12.0,
         zoom: 150.0,
         ..Background::new("background-0a1b2c3d.jpg".to_owned())
      });
      assert_eq!(
         Design::from_code(&design.code_with_background()),
         Some(design.clone())
      );
      let shared = Design::from_code(&design.code());
      assert_eq!(shared.and_then(|shared| shared.background), None);
   }

   #[test]
   fn every_button_has_its_own_background() {
      assert_eq!(Design::stock().css(), None);
      for choice in 1..8_u8 {
         for search in [false, true] {
            let mut design = Design::stock();
            design.servers.search = search;
            for button in Button::ALL {
               design
                  .servers
                  .set_bare(button, choice & 1 << button as u8 != 0);
            }
            let css = design.css().unwrap_or_default();
            for button in Button::ALL {
               assert_eq!(
                  css.contains(&format!("--{}: #00000000;", button.token())),
                  design.servers.is_bare(button),
                  "{css}"
               );
            }
            assert_eq!(Design::from_code(&design.code()), Some(design));
         }
      }
   }

   #[test]
   fn codes_from_before_the_buttons_still_work() {
      let before = |switches: &str| Servers::from_code(Place::Left, &format!(".100.10.{switches}"));
      assert_eq!(before("00"), Some(Servers::USUAL));
      assert_eq!(
         before("001"),
         Some(Servers {
            search: true,
            ..Servers::USUAL
         })
      );
      assert_eq!(before("0"), None);
   }

   fn moved() -> Design {
      let mut design = preset("Crimson");
      design.set_pieces(vec![
         Piece {
            position: Position::Docked {
               edge:   Place::Top,
               hold:   Hold::Center,
               size:   72.0,
               length: 60.5,
            },
            round: Some(24.0),
            ..Piece::new(Part::Servers)
         },
         Piece {
            position: Position::Free {
               across: 33.3,
               down:   10.0,
               wide:   25.0,
               tall:   12.5,
            },
            picture: Some(Background::new("background-0a1b2c3d.jpg".to_owned())),
            ..Piece::new(Part::Panel)
         },
         Piece {
            hidden: true,
            ..Piece::new(Part::Members)
         },
         Piece {
            picture: Some(Background::new("background-11111111.jpg".to_owned())),
            ..Piece::new(Part::Chat)
         },
         Piece::new(Part::Channels),
      ]);
      design
   }

   #[test]
   fn a_layout_comes_back_from_a_code() {
      let mut design = moved();
      assert_eq!(design.pieces.len(), 5);
      assert_eq!(design.servers.place, Place::Left);
      assert_eq!(design.servers_place(), Place::Top);
      assert_eq!(
         Design::from_code(&design.code_with_background()),
         Some(design.clone())
      );
      design.background = Some(Background::new("background-22222222.jpg".to_owned()));
      assert_eq!(
         Design::from_code(&design.code_with_background()),
         Some(design.clone())
      );
      let shared = Design::from_code(&design.code()).expect("a shared code");
      assert!(shared.picture_files().is_empty());
      assert_eq!(shared.pieces.len(), 5);
      assert!(!design.code().contains("background-"));
   }

   #[test]
   fn cards_let_the_picture_through_like_the_chat() {
      let mut design = Design::stock();
      assert!(
         !design
            .css()
            .unwrap_or_default()
            .contains("--background-base-low:")
      );
      design.background = Some(Background::new("background-22222222.jpg".to_owned()));
      design.let_picture_through(None);
      let cards = with_alpha(design.color(Area::Panel), design.solid(Area::Chat));
      assert!(
         design
            .css()
            .unwrap_or_default()
            .contains(&format!("--background-base-low: {cards};"))
      );
      design.set_color(Area::Panel, 0x10_3040);
      let css = design.css().unwrap_or_default();
      assert_eq!(css.matches("--background-base-low:").count(), 1);
      assert!(css.contains("--background-base-low: #103040"));
   }

   #[test]
   fn broken_layouts_are_refused() {
      let good = moved().code();
      assert!(Design::from_code(&good).is_some());
      for (old, new) in [
         ("|=s:", "|=x:"),
         ("|=s:", "|=s:u:0::;s:"),
         (":d22,", ":d92,"),
         (":d22,", ":d29,"),
         (":d22,", ":d2,"),
         (":24:", ":900:"),
         (":f333,", ":f,"),
         ("m:u:1", "m:u:2"),
         ("|=", "|=;"),
         ("|=", "|=|="),
      ] {
         assert!(good.contains(old), "{old} in {good}");
         assert_eq!(
            Design::from_code(&good.replacen(old, new, 1)),
            None,
            "{new}"
         );
      }
   }

   #[test]
   fn odd_places_are_pulled_into_the_window() {
      let mut design = preset("Crimson");
      design.change_piece(Part::Panel, |piece| {
         piece.position = Position::Free {
            across: 95.0,
            down:   f32::NAN,
            wide:   30.0,
            tall:   0.0,
         };
      });
      assert_eq!(design.piece(Part::Panel).position, Position::Free {
         across: 70.0,
         down:   0.0,
         wide:   30.0,
         tall:   2.0,
      });
      design.change_piece(Part::Panel, |piece| piece.position = Position::Usual);
      assert!(design.pieces.is_empty());
   }

   type Change = (&'static str, fn(&mut Design));

   const CHANGES: [Change; 25] = [
      ("color", |design| design.set_color(Area::Chat, 0x10_2030)),
      ("accent", |design| design.set_color(Area::Accent, 0xE1_1D2E)),
      ("solid", |design| design.set_solid(Area::Channels, 40.0)),
      ("round", |design| design.set_round(60.0)),
      ("gap", |design| design.set_gap(8.0)),
      ("edges", |design| design.set_edges(12.0)),
      ("width", |design| design.set_width(130.0)),
      ("bar place", |design| design.servers.place = Place::Top),
      ("bar icons", |design| design.servers.use_icons(140.0)),
      ("bar spacing", |design| design.servers.set_spacing(20.0)),
      ("bar shape", |design| design.servers.round = true),
      ("bar middle", |design| design.servers.centered = true),
      ("bar search", |design| design.servers.search = true),
      ("bar discord", |design| {
         design.servers.set_bare(Button::Discord, true)
      }),
      ("bar plus", |design| {
         design.servers.set_bare(Button::Plus, true)
      }),
      ("bar compass", |design| {
         design.servers.set_bare(Button::Compass, true)
      }),
      ("channels right", |design| design.channels_right = true),
      ("members left", |design| design.members_left = true),
      ("panel on top", |design| design.panel_on_top = true),
      ("font", |design| design.font = "Sans".to_owned()),
      ("picture", |design| {
         design.background = Some(Background::new("a.jpg".to_owned()))
      }),
      ("moved bar", |design| {
         dock(design, Part::Servers, Place::Bottom)
      }),
      ("moved channels", |design| {
         dock(design, Part::Channels, Place::Right)
      }),
      ("hidden members", |design| {
         design.change_piece(Part::Members, |piece| piece.hidden = true)
      }),
      ("round panel", |design| {
         design.change_piece(Part::Panel, |piece| piece.round = Some(20.0))
      }),
   ];

   fn dock(design: &mut Design, part: Part, edge: Place) {
      design.change_piece(part, |piece| {
         piece.position = Position::Docked {
            edge,
            hold: Hold::Fill,
            size: 0.0,
            length: 0.0,
         };
      });
   }

   #[test]
   fn no_setting_undoes_another_one() {
      for (first, one) in CHANGES {
         for (second, two) in CHANGES {
            let mut design = Design::stock();
            one(&mut design);
            two(&mut design);
            let mut other = Design::stock();
            two(&mut other);
            one(&mut other);
            assert_eq!(design, other, "{first} and {second}");
            let mut again = design.clone();
            one(&mut again);
            assert_eq!(again, design, "{first} after {second}");
            assert_eq!(
               Design::from_code(&design.code_with_background()),
               Some(design),
               "{first} and {second}"
            );
         }
      }
   }

   #[test]
   fn every_setting_changes_only_itself() {
      for (name, change) in &CHANGES[3..] {
         let mut design = Design::stock();
         change(&mut design);
         assert!(!design.changes_nothing(), "{name}");
         assert!(!design.own.contains(&true), "{name}");
         assert!(
            Area::ALL.into_iter().all(|area| design.paint(area) == 0),
            "{name}"
         );
         assert_eq!(
            design.css().is_some(),
            ["round", "bar discord", "bar plus", "bar compass"].contains(name),
            "{name}"
         );
      }
      let mut design = Design::stock();
      design.set_color(Area::Accent, 0xE1_1D2E);
      let css = design.css().unwrap_or_default();
      assert!(
         css.contains("--accent-color: #E11D2E") || css.contains("--accent-color: #e11d2e"),
         "{css}"
      );
      assert!(css.contains(OVER_GRADIENT));
      design.set_color(Area::Frame, 0x10_2030);
      assert!(!design.css().unwrap_or_default().contains(OVER_GRADIENT));
      for untouched in [
         "@mode",
         "text-normal",
         "background-base",
         "app-frame",
         "modal-background",
      ] {
         assert!(!css.contains(untouched), "{untouched} in {css}");
      }
   }

   #[test]
   fn menus_windows_cards_and_calls_leave_everything_else_alone() {
      for area in [
         Area::Menus,
         Area::Settings,
         Area::Profile,
         Area::Call,
         Area::Soundboard,
      ] {
         let mut design = Design::stock();
         design.set_color(area, 0x10_2030);
         let owned = Area::ALL
            .into_iter()
            .filter(|area| design.is_own(*area))
            .collect::<Vec<_>>();
         assert_eq!(owned, [area]);
         let css = design.css().unwrap_or_default();
         assert!(css.contains(OVER_GRADIENT), "{css}");
         for untouched in [
            "@mode",
            "text-normal",
            "background-base",
            "app-frame",
            "accent-color",
            "border",
         ] {
            assert!(!css.contains(untouched), "{untouched} in {css}");
         }
         assert_eq!(Design::from_code(&design.code()), Some(design));
      }
   }

   #[test]
   fn windows_show_the_page_behind_only_when_all_of_it_is_own() {
      let faint = format!("--background-base-lowest: #103040{FAINT}");
      let mut design = preset("Crimson");
      design.set_color(Area::Settings, 0x10_3040);
      let css = design.css().unwrap_or_default().to_lowercase();
      assert!(css.contains(&faint), "{css}");
      assert!(!css.contains(OVER_GRADIENT));
      let old = "VELA2-121214-121214-121214-1A1A1E-1A1A1E-x-x-x-103040-x-x-x-x-100-100-100-100-100-100-100-100-0-0-100-0000-";
      let design = Design::from_code(old).expect("a code from before");
      assert_eq!(design.code(), old);
      let css = design.css().unwrap_or_default().to_lowercase();
      assert!(css.contains(&faint), "{css}");
      assert!(!css.contains(OVER_GRADIENT));
   }

   #[test]
   fn a_picture_still_needs_everything_behind_the_windows() {
      let mut design = Design::stock();
      design.let_picture_through(None);
      assert!(design.owns_behind_windows() && design.is_own(Area::Settings));
   }

   #[test]
   fn another_preset_keeps_what_was_moved() {
      for (name, change) in CHANGES
         .into_iter()
         .skip(6)
         .filter(|(name, _)| !name.starts_with("bar"))
      {
         let mut design = Design::stock();
         change(&mut design);
         let before = design.clone();
         design.dress_like(&PRESETS[2]);
         assert_eq!(design.pieces, before.pieces, "{name}");
         assert_eq!(design.font, before.font, "{name}");
         assert_eq!(design.background, before.background, "{name}");
         assert_eq!(design.width, before.width, "{name}");
         assert_eq!(design.servers, before.servers, "{name}");
         assert_eq!(design.panel_on_top, before.panel_on_top, "{name}");
         assert_eq!(
            design.color(Area::Accent),
            PRESETS[2].design().color(Area::Accent),
            "{name}"
         );
      }
      let mut design = Design::stock();
      design.dress_like(&PRESETS[1]);
      assert_eq!(design, PRESETS[1].design());
      design.dress_like(&PRESETS[2]);
      assert_eq!(design, PRESETS[2].design());
   }

   #[test]
   fn the_order_of_moved_areas_stays() {
      let mut design = Design::stock();
      let mut pieces = [Part::Members, Part::TitleBar, Part::Servers, Part::Channels]
         .map(Piece::new)
         .to_vec();
      pieces[0].position = Position::Docked {
         edge:   Place::Left,
         hold:   Hold::Fill,
         size:   0.0,
         length: 100.0,
      };
      design.set_pieces(pieces.clone());
      assert_eq!(design.pieces, pieces);
      assert_eq!(Design::from_code(&design.code()), Some(design.clone()));
      design.change_piece(Part::Members, |piece| piece.position = Position::Usual);
      assert!(design.changes_nothing());
   }

   #[test]
   fn pictures_from_a_file_get_their_new_names() {
      let mut design = moved();
      design.rename_pictures(&[(
         "background-0a1b2c3d.jpg".to_owned(),
         "background-new.jpg".to_owned(),
      )]);
      assert_eq!(design.picture_files(), ["background-new.jpg"]);
      assert_eq!(design.piece(Part::Chat).picture, None);
   }

   #[test]
   fn a_picture_shines_through() {
      let mut design = preset("Crimson");
      design.let_picture_through(None);
      assert!(design.solid(Area::Frame) < 50.0);
      assert!(design.solid(Area::Chat) < 99.0);
      assert!(design.solid(Area::Panel) > 99.0);
      let mut design = preset("Bottom Bar, made for your own picture");
      design.let_picture_through(None);
      assert!(design.solid(Area::Frame) < 50.0);
      assert!(design.solid(Area::Chat) < 1.0);
   }

   #[test]
   fn codes_from_before_the_wide_bar_still_work() {
      let mut design = preset("Velacord Night");
      let code = design.code();
      assert!(code.contains("-0000-"));
      for (digit, place) in [
         ('0', Place::Left),
         ('1', Place::Right),
         ('2', Place::Top),
         ('3', Place::Bottom),
      ] {
         design.servers.place = place;
         let shared = code.replace("-0000-", &format!("-{digit}000-"));
         assert_eq!(design.code(), shared);
         assert_eq!(Design::from_code(&shared).as_ref(), Some(&design));
      }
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
         good.replace("-0000-", "-4000-"),
         good.replace("-0000-", "-0000.10.20.00-"),
         good.replace("-0000-", "-0000.100.20-"),
         good.replace("-0000-", "-0000.100.20.02-"),
         good.replace("-0000-", "-0000.100.20.0021-"),
         good.replace("-0000-", "-0000.100.20.0008-"),
         good.replace("-0000-", "-0000.100.20.0000-"),
         good.replace("-0000-", "-0000.100.20.000+1-"),
         good.replace("-0000-", "-0000.100.20.1-"),
         good.replace("-0000-", "-0000.100.20.00.1-"),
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
      design.mend_text();
      assert_eq!(design.hard_to_read(), None);
   }

   #[test]
   fn a_see_through_call_keeps_old_codes_working() {
      let mut design = preset("Crimson");
      let old = design.code();
      design.set_color(Area::Call, 0x10_2030);
      design.set_solid(Area::Call, 40.0);
      let code = design.code();
      assert!(code.contains("10203066"), "{code}");
      let back = Design::from_code(&code).expect("new code reads back");
      assert_eq!(back.solid(Area::Call), 40.0);
      assert_eq!(back.paint(Area::Call) >> 24, 0x66);
      let again = Design::from_code(&old).expect("old code still reads");
      assert_eq!(again.solid(Area::Call), 100.0);
      assert_eq!(again.code(), old);
   }

   #[test]
   fn the_soundboard_follows_the_call_until_it_gets_its_own_look() {
      let mut design = preset("Crimson");
      let old = design.code();
      design.set_color(Area::Call, 0x10_2030);
      design.set_solid(Area::Call, 0.0);
      assert_eq!(design.color(Area::Soundboard), 0x10_2030);
      assert_eq!(design.solid(Area::Soundboard), 100.0);
      assert_eq!(design.paint(Area::Soundboard), 0);
      assert!(!design.css().unwrap_or_default().contains(SOUNDBOARD));
      assert!(!design.code().contains(BOARD_MARK));

      design.set_solid(Area::Soundboard, 80.0);
      assert_eq!(design.color(Area::Soundboard), 0x10_2030);
      assert_eq!(design.solid(Area::Call), 0.0);
      let css = design.css().unwrap_or_default().to_lowercase();
      assert!(css.contains("--velacord-soundboard: #102030cc;"), "{css}");
      let code = design.code();
      assert!(code.contains("-10203000+102030CC-"), "{code}");
      assert_eq!(Design::from_code(&code), Some(design.clone()));

      design.set_color(Area::Call, 0x40_5060);
      assert_eq!(design.color(Area::Soundboard), 0x10_2030);
      assert_eq!(Design::from_code(&old).map(|again| again.code()), Some(old));
   }

   #[test]
   fn a_soundboard_look_works_without_a_call_look() {
      let mut design = Design::stock();
      design.set_solid(Area::Soundboard, 60.0);
      let code = design.code();
      assert!(code.contains("-x+12121499-"), "{code}");
      assert_eq!(Design::from_code(&code), Some(design));
      for wrong in [
         "-x+-",
         "-x+x-",
         "-x+12121-",
         "-x+121214ZZ-",
         "-x+121214+121214-",
         "-+121214-",
      ] {
         assert_eq!(
            Design::from_code(&code.replace("-x+12121499-", wrong)),
            None,
            "{wrong}"
         );
      }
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
   fn everything_stays_readable_in_a_light_design() {
      let design = preset("Paper");
      let css = design.css().unwrap_or_default();
      let written = css
         .split("; ")
         .filter_map(|line| line.trim().strip_prefix("--")?.split_once(": "))
         .filter(|(name, _)| name.starts_with("text-code") || name.starts_with("reaction-text"))
         .filter_map(|(name, color)| Some((name, parse(color)?)))
         .collect::<Vec<_>>();
      assert!(written.len() > 20, "{css}");
      for (name, color) in written {
         assert!(
            contrast(color, design.color(Area::Chat)) >= READABLE,
            "{name}"
         );
      }
      assert!(
         !preset("Crimson")
            .css()
            .unwrap_or_default()
            .contains("text-code")
      );
   }

   #[test]
   fn light_designs_ask_for_the_light_mode() {
      assert!(
         preset("Paper")
            .css()
            .is_some_and(|css| css.contains("@mode light"))
      );
      let crimson = preset("Crimson").css().unwrap_or_default();
      assert!(crimson.contains("@mode dark"));
      assert!(crimson.contains("--radius-scale: 1.00;"));
   }
}
