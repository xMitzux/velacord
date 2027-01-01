use std::path::PathBuf;

#[derive(Clone, Debug)]
pub enum Look {
   Arrangement(Arrangement),
   CameraPicture(PathBuf),
   EmojiStyle(PathBuf),
   Folders(FolderRules),
   Fonts { main: String, mono: String },
   Glass(Glass),
   Layout(Vec<ScreenPiece>),
   ServerBar(ServerBar),
   ThemeCss(String),
   ThemeCard(String),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sight {
   Clear,
   Frosted,
   #[default]
   Hidden,
   Soft,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lens {
   pub picture:    Option<PathBuf>,
   pub bend:       f32,
   pub light:      f32,
   pub saturation: f32,
   pub dim:        f32,
   pub blur:       f32,
   pub soft:       f32,
   pub shadow:     f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Glass {
   pub sight: Sight,
   pub rim:   f32,
   pub sheen: f32,
   pub shine: f32,
   pub lens:  Option<Lens>,
}

#[derive(Clone, Copy, Debug)]
pub enum Face {
   Discord,
   LoadTheme,
   System,
}

#[derive(Clone, Debug)]
pub struct ThemeFacts {
   pub name:        String,
   pub author:      Option<String>,
   pub description: Option<String>,
   pub file:        String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ImportedDesign {
   pub pictures: Vec<(String, String)>,
   pub design:   String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
   pub file:     PathBuf,
   pub across:   f32,
   pub down:     f32,
   pub zoom:     f32,
   pub blur:     f32,
   pub strength: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Surfaces {
   pub gap:      f32,
   pub round:    f32,
   pub call:     u32,
   pub channels: u32,
   pub chat:     u32,
   pub frame:    u32,
   pub members:  u32,
   pub menus:    u32,
   pub panel:    u32,
   pub profile:  u32,
   pub servers:  u32,
   pub windows:  u32,
}

#[derive(Clone, Copy, Debug)]
pub struct Wearer<'plugin> {
   pub plugin:  &'plugin str,
   pub returns: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Arrangement {
   pub picture:        Option<Picture>,
   pub surfaces:       Option<Surfaces>,
   pub channels_width: f32,
   pub channels_right: bool,
   pub members_left:   bool,
   pub panel_on_top:   bool,
   pub servers_right:  bool,
}

impl Default for Arrangement {
   fn default() -> Self {
      let [channels_right, members_left, panel_on_top, servers_right] = [false; 4];
      Self {
         picture: None,
         surfaces: None,
         channels_width: 1.0,
         channels_right,
         members_left,
         panel_on_top,
         servers_right,
      }
   }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Edge {
   Bottom,
   #[default]
   Left,
   Right,
   Top,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ServerBar {
   pub place:    Edge,
   pub centered: bool,
   pub round:    bool,
   pub search:   bool,
   pub icons:    f32,
   pub spacing:  f32,
}

impl Default for ServerBar {
   fn default() -> Self {
      let [centered, round, search] = [false; 3];
      Self {
         place: Edge::default(),
         centered,
         round,
         search,
         icons: 1.0,
         spacing: 10.0,
      }
   }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FolderIcon {
   #[default]
   Always,
   Never,
   SeveralOpen,
}

#[expect(
   clippy::struct_excessive_bools,
   reason = "every rule is its own switch"
)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FolderRules {
   pub icon:                  FolderIcon,
   pub animate:               bool,
   pub close_after_pick:      bool,
   pub close_on_home:         bool,
   pub close_on_other_server: bool,
   pub keep_icons:            bool,
   pub one_at_a_time:         bool,
   pub open_with_server:      bool,
   pub second_bar:            bool,
}

macro_rules! parts {
   ($($part:ident)*) => {
      #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
      pub enum ScreenPart {
         $($part),*
      }

      impl ScreenPart {
         pub const ALL: [Self; [$(Self::$part),*].len()] = [$(Self::$part),*];
      }
   };
}

parts! { Servers Channels Chat Members Panel TitleBar MessageBox }

#[derive(Clone, Debug, PartialEq)]
pub struct ScreenPiece {
   pub part:    ScreenPart,
   pub hidden:  bool,
   pub place:   ScreenPlace,
   pub picture: Option<Picture>,
   pub round:   Option<f32>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum ScreenPlace {
   Docked(Dock),
   Free(Spot),
   #[default]
   Usual,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Dock {
   pub edge:   Edge,
   pub length: f32,
   pub size:   f32,
   pub hold:   Hold,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Hold {
   Center,
   End,
   #[default]
   Fill,
   Start,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Spot {
   pub across: f32,
   pub wide:   f32,
   pub down:   f32,
   pub tall:   f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ZoomLens {
   pub size:   f32,
   pub zoom:   f32,
   pub speed:  f32,
   pub invert: bool,
   pub square: bool,
}
