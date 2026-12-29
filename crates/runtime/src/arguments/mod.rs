mod given;
mod rules;
#[cfg(test)] mod tests;
mod tree;

pub use given::{
   Input,
   Invocation,
   Run,
   joined,
   parse,
};
pub use rules::{
   validate,
   validate_subcommands,
};
pub use tree::{
   Leaf,
   leaves,
   rules_at,
   split_name,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ParameterKind {
   #[default]
   Text,
   Integer,
   Number,
   Boolean,
   User,
   Channel,
   Role,
   Mentionable,
   Attachment,
}

struct Facts {
   kind:   ParameterKind,
   number: u8,
   name:   &'static str,
   words:  &'static str,
}

impl Facts {
   const fn new(kind: ParameterKind, number: u8, name: &'static str, words: &'static str) -> Self {
      Self {
         kind,
         number,
         name,
         words,
      }
   }
}

const KINDS: [Facts; 9] = [
   Facts::new(ParameterKind::Text, 3, "string", "text"),
   Facts::new(ParameterKind::Integer, 4, "integer", "a whole number"),
   Facts::new(ParameterKind::Number, 10, "number", "a number"),
   Facts::new(ParameterKind::Boolean, 5, "boolean", "true or false"),
   Facts::new(ParameterKind::User, 6, "user", "a user"),
   Facts::new(ParameterKind::Channel, 7, "channel", "a channel"),
   Facts::new(ParameterKind::Role, 8, "role", "a role"),
   Facts::new(
      ParameterKind::Mentionable,
      9,
      "mentionable",
      "a user or a role",
   ),
   Facts::new(ParameterKind::Attachment, 11, "attachment", "a file"),
];

impl ParameterKind {
   const fn facts(self) -> &'static Facts {
      &KINDS[self as usize]
   }

   #[must_use]
   pub const fn discord_type(self) -> u8 {
      self.facts().number
   }

   #[must_use]
   pub fn named(name: &str) -> Option<Self> {
      let name = if name == "text" { "string" } else { name };
      let mut kinds = KINDS.iter();
      kinds
         .find(|facts| facts.name == name)
         .map(|facts| facts.kind)
   }

   const fn counts(self) -> bool {
      matches!(self, Self::Integer | Self::Number)
   }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attachment {
   pub bytes:        Vec<u8>,
   pub filename:     String,
   pub content_type: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
   Attachment(Attachment),
   Boolean(bool),
   Channel(u64),
   Integer(i64),
   Mentionable(u64),
   Number(f64),
   Role(u64),
   Text(String),
   User(u64),
}

impl Value {
   const fn kind(&self) -> ParameterKind {
      match self {
         Self::Attachment(_) => ParameterKind::Attachment,
         Self::Boolean(_) => ParameterKind::Boolean,
         Self::Channel(_) => ParameterKind::Channel,
         Self::Integer(_) => ParameterKind::Integer,
         Self::Mentionable(_) => ParameterKind::Mentionable,
         Self::Number(_) => ParameterKind::Number,
         Self::Role(_) => ParameterKind::Role,
         Self::Text(_) => ParameterKind::Text,
         Self::User(_) => ParameterKind::User,
      }
   }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Argument {
   pub name:  String,
   pub value: Value,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
   pub name:  String,
   pub value: Value,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ArgumentRule {
   pub kind:          ParameterKind,
   pub name:          String,
   pub description:   String,
   pub required:      bool,
   pub choices:       Vec<Choice>,
   pub suggested:     bool,
   pub channel_types: Vec<u16>,
   pub floor_value:   Option<f64>,
   pub ceiling_value: Option<f64>,
   pub min_chars:     Option<u32>,
   pub max_chars:     Option<u32>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum SubcommandKind {
   Group(Vec<Subcommand>),
   Leaf(Vec<ArgumentRule>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Subcommand {
   pub kind:        SubcommandKind,
   pub name:        String,
   pub description: String,
}
