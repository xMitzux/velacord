use crate::{
   IconChoice,
   LookOfButton,
   LookOfRow,
};

#[derive(Clone, Debug)]
pub struct PagePlan {
   pub dialog: Option<DialogPlan>,
   pub title:  String,
   pub root:   NodeOnPage,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DialogSize {
   Large,
   Medium,
   Side,
   Small,
}

#[derive(Clone, Debug)]
pub struct DialogPlan {
   pub size:     DialogSize,
   pub subtitle: Option<String>,
   pub footer:   Option<NodeOnPage>,
}

#[derive(Clone, Debug)]
pub struct NodeOnPage {
   pub children: Vec<Self>,
   pub kind:     KindOfPage,
   pub key:      u32,
}

#[derive(Clone, Debug)]
pub enum PageTouch {
   Dismissed,
   Pressed(u32),
   Toggled(u32, bool),
   Typed(u32, String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
   Center,
   End,
   Start,
   Stretch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Space {
   None,
   Xs,
   Sm,
   Md,
   Lg,
   Xl,
}

impl Space {
   #[must_use]
   pub const fn px(self) -> f32 {
      const SIZES: [f32; 6] = [0.0, 4.0, 8.0, 12.0, 16.0, 24.0];
      SIZES[self as usize]
   }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextStyle {
   Body,
   Code { highlight: bool },
   Heading,
   Label,
   Muted,
}

#[derive(Clone, Debug)]
pub enum KindOfPage {
   Column {
      align: Align,
      gap:   Space,
   },
   Row {
      align: Align,
      gap:   Space,
      wrap:  bool,
   },
   Scroll {
      columns:    u8,
      max_height: Option<u32>,
   },
   Split {
      height: Option<u32>,
      side:   u32,
   },
   Card {
      accent: Option<u32>,
      title:  Option<String>,
   },
   Divider,

   Text {
      color: Option<u32>,
      style: TextStyle,
      text:  String,
   },
   Badge {
      color: Option<u32>,
      text:  String,
   },
   Stat {
      accent: Option<u32>,
      hint:   Option<String>,
      label:  String,
      value:  String,
   },
   Progress {
      label: String,
      value: f32,
   },
   Icon(IconChoice),
   Image {
      width:     u32,
      height:    u32,
      url:       String,
      pressable: bool,
   },

   Button {
      icon:     Option<IconChoice>,
      label:    String,
      style:    LookOfButton,
      active:   bool,
      disabled: bool,
   },
   Checkbox {
      checked: bool,
      label:   String,
   },
   Toggle {
      on:    bool,
      label: String,
   },
   Input {
      placeholder: String,
      text:        String,
      filled:      u32,
      multiline:   bool,
      search:      bool,
   },
   Slider {
      value: f32,
      min:   f32,
      max:   f32,
      step:  f32,
      marks: Vec<MarkOnSlider>,
   },
   Select {
      entries:  Vec<EntryInSelect>,
      selected: Option<String>,
   },
   Segmented {
      selected: Option<String>,
      entries:  Vec<EntryInSelect>,
   },
   Radio {
      entries:  Vec<EntryInSelect>,
      selected: Option<String>,
   },
   ListItem(ListItem),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageCommand {
   Badge,
   Card,
   Checkbox,
   ListItem,
   Progress,
   Radio,
   Segmented,
   Slider,
   Split,
   Stat,
}

#[derive(Clone, Debug)]
pub struct EntryInSelect {
   pub label: String,
   pub value: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MarkOnSlider {
   pub label: Option<String>,
   pub value: f32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListItem {
   pub lead:      Option<Lead>,
   pub label:     String,
   pub color:     Option<u32>,
   pub profile:   Option<Person>,
   pub menu:      Vec<LookOfRow>,
   pub active:    bool,
   pub pressable: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Lead {
   Dot(u32),
   Glyph(IconChoice, Option<u32>),
   Picture(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Person {
   pub channel: Option<u64>,
   pub guild:   Option<u64>,
   pub user:    u64,
}
