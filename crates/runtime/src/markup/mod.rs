mod clock;
mod names;
mod pictures;
mod reader;
#[cfg(test)] mod tests;

use std::fmt::{
   self,
   Write,
};

pub use clock::{
   Clock,
   ClockStyle,
   half_day,
   offset_here,
   utc_offset,
};
pub use names::{
   KnownNames,
   Role,
   Server,
   names_around,
   place_of_message,
   server_of_channel,
};
pub use reader::parse;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Mention {
   Everyone,
   Here,
   User(u64),
   Role(u64),
   Channel(u64),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Emoji {
   Unicode(String),
   Custom {
      id:       u64,
      name:     String,
      animated: bool,
   },
}

impl Emoji {
   #[must_use]
   pub fn url(&self, px: u32) -> Option<String> {
      let Self::Custom { id, animated, .. } = self else {
         return None;
      };
      let kind = if *animated { "gif" } else { "png" };
      Some(format!(
         "https://cdn.discordapp.com/emojis/{id}.{kind}?size={px}"
      ))
   }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Style(u8);

impl Style {
   pub const NONE: Self = Self(0);
   pub const BOLD: Self = Self::nth(0);
   pub const ITALIC: Self = Self::nth(1);
   pub const UNDERLINE: Self = Self::nth(2);
   pub const STRIKE: Self = Self::nth(3);
   pub const SPOILER: Self = Self::nth(4);
   pub const CODE: Self = Self::nth(5);
   pub const LINK: Self = Self::nth(6);

   const fn nth(place: u32) -> Self {
      Self(1 << place)
   }

   #[must_use]
   pub const fn with(self, more: Self) -> Self {
      Self(self.0 | more.0)
   }

   #[must_use]
   pub const fn has(self, wanted: Self) -> bool {
      self.with(wanted).0 == self.0
   }

   #[must_use]
   pub const fn is_plain(self) -> bool {
      self.0 == Self::NONE.0
   }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Item {
   Text(String),
   Emoji(Emoji),
   Mention(Mention),
   Command(String),
   Page(&'static str),
   Time { secs: i64, style: ClockStyle },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
   pub style: Style,
   pub item:  Item,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum KindOfLine {
   #[default]
   Text,
   Subtext,
   Heading(u8),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Line {
   pub kind:   KindOfLine,
   pub quote:  bool,
   pub bullet: u8,
   pub spans:  Vec<Span>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Block {
   Code { text: String, quote: bool },
   Line(Line),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Markup {
   pub jumbo:  bool,
   pub blocks: Vec<Block>,
}

impl Markup {
   fn spans(&self) -> impl Iterator<Item = &Span> {
      self.blocks.iter().flat_map(|block| {
         match block {
            Block::Line(line) => line.spans.as_slice(),
            Block::Code { .. } => &[],
         }
      })
   }

   #[must_use]
   pub fn mentions(&self) -> Vec<Mention> {
      let mut found = Vec::new();
      for span in self.spans() {
         if let Item::Mention(mention) = span.item
            && !found.contains(&mention)
         {
            found.push(mention);
         }
      }
      found
   }
}

struct Plain<'a> {
   names: &'a KnownNames,
   clock: &'a Clock,
   now:   i64,
}

impl Plain<'_> {
   fn item(&self, out: &mut String, item: &Item) -> fmt::Result {
      match item {
         Item::Text(text) | Item::Emoji(Emoji::Unicode(text)) => out.write_str(text),
         Item::Page(name) => out.write_str(name),
         Item::Command(name) => write!(out, "/{name}"),
         Item::Emoji(Emoji::Custom { name, .. }) => write!(out, ":{name}:"),
         Item::Mention(mention) => out.write_str(&self.names.label(*mention)),
         Item::Time { secs, style } => out.write_str(&self.clock.format(*secs, *style, self.now)),
      }
   }

   fn block(&self, out: &mut String, block: &Block) -> fmt::Result {
      let line = match block {
         Block::Line(line) => line,
         Block::Code { text, .. } => return out.write_str(text),
      };
      if let Some(depth) = line.bullet.checked_sub(1) {
         write!(out, "{:1$}• ", "", usize::from(depth) * 2)?;
      }
      line
         .spans
         .iter()
         .try_for_each(|span| self.item(out, &span.item))
   }
}

#[must_use]
pub fn plain(markup: &Markup, names: &KnownNames, clock: &Clock, now: i64) -> String {
   let plain = Plain { names, clock, now };
   let lines = markup.blocks.iter().map(|block| {
      let mut line = String::new();
      plain
         .block(&mut line, block)
         .expect("a string takes every text");
      line
   });
   lines.collect::<Vec<_>>().join("\n")
}
