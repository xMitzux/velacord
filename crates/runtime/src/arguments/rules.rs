use super::{
   ArgumentRule,
   Choice,
   KindOfBranch,
   KindOfValue,
   Subcommand,
};

const LETTERS_PER_NAME: usize = 32;
const LONGEST_DESCRIPTION: usize = 100;
const MOST: usize = 25;

struct KnownNames<'a> {
   what: &'a str,
   used: Vec<String>,
}

impl KnownNames<'_> {
   fn take(&mut self, name: &str) -> Result<String, String> {
      let what = self.what;
      let name = name.trim().to_lowercase();
      let fits = (1..=LETTERS_PER_NAME).contains(&name.chars().count());
      if !fits || name.contains(char::is_whitespace) {
         return Err(format!(
            "{what} {name:?} can't be named like that: 1 to {LETTERS_PER_NAME} characters and no \
             spaces"
         ));
      }
      if self.used.contains(&name) {
         return Err(format!("{what} {name:?} exists more than once"));
      }
      self.used.push(name.clone());
      Ok(name)
   }
}

fn describe(description: &str, name: &str) -> String {
   let words = description.trim();
   let words = if words.is_empty() { name } else { words };
   words.chars().take(LONGEST_DESCRIPTION).collect()
}

pub fn validate(parameters: Vec<ArgumentRule>) -> Result<Vec<ArgumentRule>, String> {
   if parameters.len() > MOST {
      return Err(format!("a command can't have over {MOST} parameters"));
   }
   let mut names = KnownNames {
      what: "parameter",
      used: Vec::new(),
   };
   let mut optional = false;
   let checked = parameters.into_iter().map(|mut parameter| {
      parameter.name = names.take(&parameter.name)?;
      parameter.description = describe(&parameter.description, &parameter.name);
      if parameter.required && optional {
         let name = &parameter.name;
         return Err(format!(
            "{name:?} is required, so it can't follow an optional one"
         ));
      }
      optional = !parameter.required;
      match problem(&parameter) {
         Some(problem) => Err(problem),
         None => Ok(parameter),
      }
   });
   checked.collect()
}

fn problem(parameter: &ArgumentRule) -> Option<String> {
   let ArgumentRule {
      kind,
      name,
      choices,
      floor_value,
      ceiling_value,
      min_chars,
      max_chars,
      ..
   } = parameter;
   let takes = kind.facts().words;
   let text = *kind == KindOfValue::Text;
   let has_bounds = floor_value.or(*ceiling_value).is_some();
   let has_lengths = min_chars.or(*max_chars).is_some();

   if choices.len() > MOST {
      return Some(format!("{name} offers over {MOST} choices"));
   }
   if !choices.is_empty() && !text && !kind.counts() {
      return Some(format!("{name} is for {takes}, choices don't work there"));
   }
   if let Some(Choice { name: choice, .. }) = choices.iter().find(|choice| !fits(*kind, choice)) {
      return Some(format!(
         "the choice {choice:?} of {name} has to have a name and be {takes}"
      ));
   }
   if has_bounds && !kind.counts() {
      return Some(format!(
         "{name} is for {takes}, a lowest and highest don't work there"
      ));
   }
   if has_lengths && !text {
      return Some(format!(
         "{name} is for {takes}, a length doesn't work there"
      ));
   }
   if !parameter.channel_types.is_empty() && *kind != KindOfValue::Channel {
      return Some(format!(
         "{name} is for {takes}, kinds of channels don't work there"
      ));
   }
   if parameter.suggested && !(text && choices.is_empty()) {
      return Some(format!(
         "{name} can only suggest things if it's text and has no choices"
      ));
   }
   let low = floor_value.unwrap_or(f64::MIN);
   let high = ceiling_value.unwrap_or(f64::MAX);
   let lengths = min_chars.unwrap_or(0)..=max_chars.unwrap_or(u32::MAX);
   if !low.is_finite() || !high.is_finite() || low > high || lengths.is_empty() {
      return Some(format!("the lowest of {name} is above its highest"));
   }
   None
}

fn fits(kind: KindOfValue, choice: &Choice) -> bool {
   let given = choice.value.kind();
   let widens = kind == KindOfValue::Number && given == KindOfValue::Integer;
   !choice.name.trim().is_empty() && (given == kind || widens)
}

pub fn check_branches(subcommands: Vec<Subcommand>) -> Result<Vec<Subcommand>, String> {
   check_level(subcommands, true)
}

fn check_level(level: Vec<Subcommand>, groups: bool) -> Result<Vec<Subcommand>, String> {
   if !(1..=MOST).contains(&level.len()) {
      return Err(format!("a group can have 1 to {MOST} subcommands"));
   }
   let mut names = KnownNames {
      what: "subcommand",
      used: Vec::new(),
   };
   let checked = level.into_iter().map(|subcommand| {
      let name = names.take(&subcommand.name)?;
      let kind = match subcommand.kind {
         KindOfBranch::Leaf(parameters) => KindOfBranch::Leaf(validate(parameters)?),
         KindOfBranch::Group(level) if groups => KindOfBranch::Group(check_level(level, false)?),
         KindOfBranch::Group(_) => {
            return Err(format!("the group {name:?} is inside another one"));
         },
      };
      Ok(Subcommand {
         kind,
         description: describe(&subcommand.description, &name),
         name,
      })
   });
   checked.collect()
}
