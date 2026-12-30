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
   check_branches,
   validate,
};
pub use tree::{
   Leaf,
   leaves,
   name_in_two,
   rules_at,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum KindOfValue {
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
   kind:   KindOfValue,
   number: u8,
   name:   &'static str,
   words:  &'static str,
}

impl Facts {
   const fn new(kind: KindOfValue, number: u8, name: &'static str, words: &'static str) -> Self {
      Self {
         kind,
         number,
         name,
         words,
      }
   }
}

const KINDS: [Facts; 9] = [
   Facts::new(KindOfValue::Text, 3, "string", "text"),
   Facts::new(KindOfValue::Integer, 4, "integer", "a whole number"),
   Facts::new(KindOfValue::Number, 10, "number", "a number"),
   Facts::new(KindOfValue::Boolean, 5, "boolean", "true or false"),
   Facts::new(KindOfValue::User, 6, "user", "a user"),
   Facts::new(KindOfValue::Channel, 7, "channel", "a channel"),
   Facts::new(KindOfValue::Role, 8, "role", "a role"),
   Facts::new(
      KindOfValue::Mentionable,
      9,
      "mentionable",
      "someone, or one of the roles",
   ),
   Facts::new(KindOfValue::Attachment, 11, "attachment", "a file"),
];

impl KindOfValue {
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
   const fn kind(&self) -> KindOfValue {
      match self {
         Self::Attachment(_) => KindOfValue::Attachment,
         Self::Boolean(_) => KindOfValue::Boolean,
         Self::Channel(_) => KindOfValue::Channel,
         Self::Integer(_) => KindOfValue::Integer,
         Self::Mentionable(_) => KindOfValue::Mentionable,
         Self::Number(_) => KindOfValue::Number,
         Self::Role(_) => KindOfValue::Role,
         Self::Text(_) => KindOfValue::Text,
         Self::User(_) => KindOfValue::User,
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
   pub kind:          KindOfValue,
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
pub enum KindOfBranch {
   Group(Vec<Subcommand>),
   Leaf(Vec<ArgumentRule>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Subcommand {
   pub kind:        KindOfBranch,
   pub name:        String,
   pub description: String,
}
