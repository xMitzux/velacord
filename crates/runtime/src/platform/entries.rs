use crate::{
   ChoiceSpec,
   IconSpec,
   arguments::{
      Parameter,
      Subcommand,
   },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuTarget {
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
pub struct WasmAction {
   pub id:          u64,
   pub target:      MenuTarget,
   pub plugin:      String,
   pub row:         ChoiceSpec,
   pub children:    Vec<ChoiceSpec>,
   pub conditional: bool,
   pub priority:    i32,
}

macro_rules! picker_rows {
   ($($name:ident)*) => {
      $(
         #[derive(Clone, Debug)]
         pub struct $name {
            pub id:     u64,
            pub row:    ChoiceSpec,
            pub plugin: String,
         }
      )*
   };
}

picker_rows! {
   WasmEmojiAction
   WasmGifAction
   WasmStickerAction
}

#[derive(Clone, Debug)]
pub struct PickedEmoji {
   pub id:       u64,
   pub animated: bool,
   pub name:     String,
}

#[derive(Clone, Debug)]
pub struct PickedGif {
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
pub struct WasmTab {
   pub id:       u64,
   pub icon:     Option<IconSpec>,
   pub title:    String,
   pub plugin:   String,
   pub priority: i32,
}

#[derive(Clone, Debug)]
pub struct WasmCompletions {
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
pub struct WasmCommand {
   pub id:          u64,
   pub plugin:      String,
   pub icon:        Option<IconSpec>,
   pub name:        String,
   pub description: String,
   pub subcommands: Vec<Subcommand>,
   pub parameters:  Option<Vec<Parameter>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommandOutcome {
   Nothing,
   Send(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gesture {
   Edit,
   Reply,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct TapModifiers {
   pub ctrl:  bool,
   pub shift: bool,
}
