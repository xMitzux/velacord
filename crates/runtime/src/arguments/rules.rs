use super::{
   ArgumentRule,
   Choice,
   ParameterKind,
   Subcommand,
   SubcommandKind,
};

const LONGEST_NAME: usize = 32;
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
      let fits = (1..=LONGEST_NAME).contains(&name.chars().count());
      if !fits || name.contains(char::is_whitespace) {
         return Err(format!(
            "{what} {name:?} needs a name of 1 to {LONGEST_NAME} characters without spaces"
         ));
      }
      if self.used.contains(&name) {
         return Err(format!("{what} {name:?} is declared twice"));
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
      return Err(format!("more than {MOST} parameters"));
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
            "required parameter {name:?} comes after an optional one"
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
   let text = *kind == ParameterKind::Text;
   let has_bounds = floor_value.or(*ceiling_value).is_some();
   let has_lengths = min_chars.or(*max_chars).is_some();

   if choices.len() > MOST {
      return Some(format!("{name} has more than {MOST} choices"));
   }
   if !choices.is_empty() && !text && !kind.counts() {
      return Some(format!("{name} takes {takes}, which has no choices"));
   }
   if let Some(Choice { name: choice, .. }) = choices.iter().find(|choice| !fits(*kind, choice)) {
      return Some(format!(
         "{name}'s choice {choice:?} needs a name and {takes}"
      ));
   }
   if has_bounds && !kind.counts() {
      return Some(format!("{name} takes {takes}, which has no bounds"));
   }
   if has_lengths && !text {
      return Some(format!("{name} takes {takes}, which has no length"));
   }
   if !parameter.channel_types.is_empty() && *kind != ParameterKind::Channel {
      return Some(format!("{name} takes {takes}, not a channel"));
   }
   if parameter.suggested && !(text && choices.is_empty()) {
      return Some(format!(
         "{name} only takes suggestions as text without choices"
      ));
   }
   let low = floor_value.unwrap_or(f64::MIN);
   let high = ceiling_value.unwrap_or(f64::MAX);
   let lengths = min_chars.unwrap_or(0)..=max_chars.unwrap_or(u32::MAX);
   if !low.is_finite() || !high.is_finite() || low > high || lengths.is_empty() {
      return Some(format!("{name}'s bounds are out of order"));
   }
   None
}

fn fits(kind: ParameterKind, choice: &Choice) -> bool {
   let given = choice.value.kind();
   let widens = kind == ParameterKind::Number && given == ParameterKind::Integer;
   !choice.name.trim().is_empty() && (given == kind || widens)
}

pub fn validate_subcommands(subcommands: Vec<Subcommand>) -> Result<Vec<Subcommand>, String> {
   check_level(subcommands, true)
}

fn check_level(level: Vec<Subcommand>, groups: bool) -> Result<Vec<Subcommand>, String> {
   if !(1..=MOST).contains(&level.len()) {
      return Err(format!("a group holds 1 to {MOST} subcommands"));
   }
   let mut names = KnownNames {
      what: "subcommand",
      used: Vec::new(),
   };
   let checked = level.into_iter().map(|subcommand| {
      let name = names.take(&subcommand.name)?;
      let kind = match subcommand.kind {
         SubcommandKind::Leaf(parameters) => SubcommandKind::Leaf(validate(parameters)?),
         SubcommandKind::Group(level) if groups => {
            SubcommandKind::Group(check_level(level, false)?)
         },
         SubcommandKind::Group(_) => {
            return Err(format!("group {name:?} sits in another group"));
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
