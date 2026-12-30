use crate::{
   IconChoice,
   LookOfRow,
   arguments::{
      ArgumentRule,
      Subcommand,
   },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WhereInMenu {
   Camera,
   Channel,
   Folder,
   Guild,
   Message,
   Role,
   StreamQuality,
   User,
   WatchedStream,
}

#[derive(Clone, Debug)]
pub struct PluginAction {
   pub id:          u64,
   pub target:      WhereInMenu,
   pub plugin:      String,
   pub row:         LookOfRow,
   pub children:    Vec<LookOfRow>,
   pub conditional: bool,
   pub priority:    i32,
}

macro_rules! picker_rows {
   ($($name:ident)*) => {
      $(
         #[derive(Clone, Debug)]
         pub struct $name {
            pub id:     u64,
            pub row:    LookOfRow,
            pub plugin: String,
         }
      )*
   };
}

picker_rows! {
   WasmEmojiAction
   GifRow
   WasmStickerAction
}

#[derive(Clone, Debug)]
pub struct PickedEmoji {
   pub id:       u64,
   pub animated: bool,
   pub name:     String,
}

#[derive(Clone, Debug)]
pub struct ChosenGif {
   pub width:  u32,
   pub height: u32,
   pub src:    Option<String>,
   pub url:    String,
}

#[derive(Clone, Debug)]
pub struct PickedSticker {
   pub id:          u64,
   pub format_type: u64,
   pub name:        String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Picker {
   Emoji,
   Sticker,
}

#[derive(Clone, Debug)]
pub struct PluginTab {
   pub id:       u64,
   pub icon:     Option<IconChoice>,
   pub title:    String,
   pub plugin:   String,
   pub priority: i32,
}

#[derive(Clone, Debug)]
pub struct WasmHints {
   pub id:     u64,
   pub rows:   Vec<Completion>,
   pub plugin: String,
}

#[derive(Clone, Debug)]
pub struct Completion {
   pub insert: String,
   pub name:   String,
}

#[derive(Clone, Debug)]
pub struct PluginCommand {
   pub id:          u64,
   pub plugin:      String,
   pub icon:        Option<IconChoice>,
   pub name:        String,
   pub description: String,
   pub subcommands: Vec<Subcommand>,
   pub parameters:  Option<Vec<ArgumentRule>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommandEnd {
   Nothing,
   Send(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gesture {
   Edit,
   Reply,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct TapKeys {
   pub ctrl:  bool,
   pub shift: bool,
}
