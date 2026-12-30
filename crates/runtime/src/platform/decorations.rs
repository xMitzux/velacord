#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decoration {
   AuthorName,
   AuthorRole,
   ChannelEnd,
   ChannelStart,
   NameSpot,
   MentionName,
   MessageContent,
   MessageContentAbove,
   MessageContentMarkup,
   HeaderOfMessage,
   MessageText,
   ProfileSection,
   ReactionFaces,
   ServerTooltip,
}

#[derive(Clone, Debug)]
pub struct WasmMark {
   pub id:         u64,
   pub decoration: Decoration,
   pub plugin:     String,
   pub title:      String,
   pub priority:   i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rendered {
   pub pieces:   Vec<Piece>,
   pub tint:     Option<u32>,
   pub priority: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Piece {
   pub color: Option<u32>,
   pub icons: Vec<Glyph>,
   pub text:  String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Glyph {
   pub color:      Option<u32>,
   pub frame_time: u32,
   pub frames:     Vec<String>,
   pub tip:        Option<String>,
   pub uri:        Option<String>,
}

impl Rendered {
   pub fn icons(&self) -> impl Iterator<Item = &Glyph> {
      let pieces = self.pieces.iter();
      pieces.flat_map(|piece| piece.icons.iter())
   }

   #[must_use]
   pub fn color(&self) -> Option<u32> {
      let mut colors = self.pieces.iter().filter_map(|piece| piece.color);
      colors.next()
   }

   #[must_use]
   pub fn text(&self) -> String {
      let mut whole = String::new();
      for piece in &self.pieces {
         whole.push_str(&piece.text);
      }
      whole
   }
}
