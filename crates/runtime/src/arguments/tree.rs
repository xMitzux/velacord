use super::{
   ArgumentRule,
   KindOfBranch,
   Subcommand,
};

#[derive(Clone, Debug, PartialEq)]
pub struct Leaf {
   pub path:        Vec<String>,
   pub parameters:  Vec<ArgumentRule>,
   pub description: String,
}

impl Leaf {
   fn under(mut self, name: &str) -> Self {
      self.path.insert(0, name.to_owned());
      self
   }
}

impl Subcommand {
   fn leaf(&self, parameters: &[ArgumentRule]) -> Leaf {
      Leaf {
         path:        vec![self.name.clone()],
         parameters:  parameters.to_vec(),
         description: self.description.clone(),
      }
   }
}

#[must_use]
pub fn leaves(level: &[Subcommand]) -> Vec<Leaf> {
   let mut found = Vec::new();
   for subcommand in level {
      match &subcommand.kind {
         KindOfBranch::Leaf(parameters) => found.push(subcommand.leaf(parameters)),
         KindOfBranch::Group(inner) => {
            let inner = leaves(inner).into_iter();
            found.extend(inner.map(|leaf| leaf.under(&subcommand.name)));
         },
      }
   }
   found
}

fn named<'a>(level: &'a [Subcommand], name: &str) -> Option<&'a Subcommand> {
   let mut level = level.iter();
   level.find(|subcommand| subcommand.name.eq_ignore_ascii_case(name))
}

pub(super) fn end_of_path(level: &[Subcommand], path: &[String]) -> Option<Leaf> {
   let (first, further) = path.split_first()?;
   let subcommand = named(level, first)?;
   match &subcommand.kind {
      KindOfBranch::Leaf(parameters) => further.is_empty().then(|| subcommand.leaf(parameters)),
      KindOfBranch::Group(inner) => {
         end_of_path(inner, further).map(|leaf| leaf.under(&subcommand.name))
      },
   }
}

pub(super) fn follow<'a>(level: &[Subcommand], text: &'a str) -> Result<(Leaf, &'a str), String> {
   let text = text.trim_start();
   let end = text.find(char::is_whitespace).unwrap_or(text.len());
   let (word, rest) = text.split_at(end);
   let rest = rest.trim_start();
   let Some(subcommand) = named(level, word) else {
      let names = level.iter().map(|subcommand| subcommand.name.as_str());
      return Err(pick_one(names));
   };
   match &subcommand.kind {
      KindOfBranch::Leaf(parameters) => Ok((subcommand.leaf(parameters), rest)),
      KindOfBranch::Group(inner) => {
         let (leaf, rest) = follow(inner, rest)?;
         Ok((leaf.under(&subcommand.name), rest))
      },
   }
}

pub(super) fn pick_one<S: AsRef<str>>(names: impl Iterator<Item = S>) -> String {
   let mut message = "say which one: ".to_owned();
   for (at, name) in names.enumerate() {
      if at > 0 {
         message += ", ";
      }
      message += name.as_ref();
   }
   message
}

#[must_use]
pub fn rules_at(
   parameters: &[ArgumentRule],
   subcommands: &[Subcommand],
   path: &[String],
) -> Option<Vec<ArgumentRule>> {
   match (subcommands, path) {
      ([], []) => Some(parameters.to_vec()),
      ([], _) => None,
      (level, path) => Some(end_of_path(level, path)?.parameters),
   }
}

#[must_use]
pub fn name_in_two(name: &str) -> (String, Vec<String>) {
   let name = name.trim().trim_start_matches('/').to_lowercase();
   let mut words = name.split_whitespace().map(str::to_owned);
   (words.next().unwrap_or_default(), words.collect())
}
