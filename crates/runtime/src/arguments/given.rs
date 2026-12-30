use super::{
   Argument,
   ArgumentRule,
   KindOfValue,
   Subcommand,
   Value,
   tree::{
      end_of_path,
      follow,
      leaves,
      pick_one,
   },
};

#[derive(Clone, Debug)]
pub enum Input<'a> {
   Picked(Vec<Argument>),
   Typed(&'a str),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Invocation {
   pub path:      Vec<String>,
   pub arguments: Vec<Argument>,
}

pub enum Run {
   Invoked(Invocation),
   Text(String),
}

impl Run {
   pub fn of(
      input: Input<'_>,
      path: &[String],
      parameters: Option<&[ArgumentRule]>,
      subcommands: &[Subcommand],
   ) -> Result<Self, String> {
      if parameters.is_none() && path.is_empty() {
         return Ok(Self::Text(match input {
            Input::Typed(text) => text.trim().to_owned(),
            Input::Picked(picked) => joined(&picked),
         }));
      }
      let (path, arguments) = if subcommands.is_empty() {
         if let Some(word) = path.first() {
            return Err(format!("{word} isn't one of its subcommands"));
         }
         (Vec::new(), parse(parameters.unwrap_or_default(), input)?)
      } else {
         invoke(subcommands, path, input)?
      };
      Ok(Self::Invoked(Invocation { path, arguments }))
   }
}

fn invoke(
   subcommands: &[Subcommand],
   path: &[String],
   input: Input<'_>,
) -> Result<(Vec<String>, Vec<Argument>), String> {
   if let Input::Typed(text) = input {
      let line = format!("{} {text}", path.join(" "));
      let (leaf, rest) = follow(subcommands, &line)?;
      return Ok((leaf.path, parse(&leaf.parameters, Input::Typed(rest))?));
   }
   let Some(leaf) = end_of_path(subcommands, path) else {
      let known = leaves(subcommands).into_iter();
      return Err(pick_one(known.map(|leaf| leaf.path.join(" "))));
   };
   Ok((leaf.path, parse(&leaf.parameters, input)?))
}

pub fn parse(parameters: &[ArgumentRule], input: Input<'_>) -> Result<Vec<Argument>, String> {
   match input {
      Input::Typed(text) => typed(parameters, text),
      Input::Picked(given) => picked(parameters, &given),
   }
}

fn missing(parameter: &ArgumentRule) -> String {
   format!("{} has to be filled in", parameter.name)
}

fn typed(parameters: &[ArgumentRule], text: &str) -> Result<Vec<Argument>, String> {
   let mut arguments = Vec::with_capacity(parameters.len());
   let mut open = parameters;
   let mut rest = text.trim();
   while let ([parameter, later @ ..], false) = (open, rest.is_empty()) {
      let word;
      if later.is_empty() && parameter.kind == KindOfValue::Text {
         (word, rest) = (whole(rest), "");
      } else {
         (word, rest) = next_word(rest)?;
      }
      arguments.push(parameter.fill(Value::Text(word.to_owned()))?);
      open = later;
   }
   if !rest.is_empty() {
      return Err(format!(
         "{rest:?} is left over, the command has no place for it"
      ));
   }
   let forgotten = open.iter().find(|parameter| parameter.required);
   forgotten.map_or(Ok(arguments), |parameter| Err(missing(parameter)))
}

fn whole(text: &str) -> &str {
   let inside = text
      .strip_prefix('"')
      .and_then(|text| text.strip_suffix('"'));
   inside.filter(|text| !text.contains('"')).unwrap_or(text)
}

fn next_word(text: &str) -> Result<(&str, &str), String> {
   let (word, rest) = if let Some(quoted) = text.strip_prefix('"') {
      let split = quoted.split_once('"');
      split.ok_or_else(|| "there's a quote without its end".to_owned())?
   } else {
      let end = text.find(char::is_whitespace);
      text.split_at(end.unwrap_or(text.len()))
   };
   Ok((word, rest.trim_start()))
}

fn picked(parameters: &[ArgumentRule], given: &[Argument]) -> Result<Vec<Argument>, String> {
   let mut arguments = Vec::with_capacity(parameters.len());
   for parameter in parameters {
      let mut given = given.iter();
      if let Some(argument) = given.find(|argument| argument.name == parameter.name) {
         arguments.push(parameter.fill(argument.value.clone())?);
      } else if parameter.required {
         return Err(missing(parameter));
      }
   }
   let known = |name: &str| parameters.iter().any(|parameter| parameter.name == name);
   match given.iter().find(|argument| !known(&argument.name)) {
      Some(Argument { name, .. }) => Err(format!("the command knows no option called {name}")),
      None => Ok(arguments),
   }
}

#[expect(clippy::cast_precision_loss, reason = "Discord counts in f64")]
const fn as_number(whole: i64) -> f64 {
   whole as f64
}

fn same(left: &Value, right: &Value) -> bool {
   match (left, right) {
      (Value::Integer(whole), Value::Number(number))
      | (Value::Number(number), Value::Integer(whole)) => {
         (as_number(*whole) - number).abs() < f64::EPSILON
      },
      _ => left == right,
   }
}

impl ArgumentRule {
   fn fill(&self, value: Value) -> Result<Argument, String> {
      Ok(Argument {
         value: self.accept(value)?,
         name:  self.name.clone(),
      })
   }

   fn accept(&self, value: Value) -> Result<Value, String> {
      if let Value::Text(text) = &value {
         let mut choices = self.choices.iter();
         if let Some(choice) = choices.find(|choice| choice.name.eq_ignore_ascii_case(text)) {
            return self.convert(choice.value.clone());
         }
      }
      let value = match value {
         Value::Text(text) => self.read(&text)?,
         other => self.convert(other)?,
      };
      if self.choices.is_empty() {
         return self.outside(&value).map_or(Ok(value), Err);
      }
      match self
         .choices
         .iter()
         .find(|choice| same(&choice.value, &value))
      {
         Some(choice) => self.convert(choice.value.clone()),
         None => {
            let names = self.choices.iter().map(|choice| choice.name.as_str());
            let names = names.collect::<Vec<_>>().join(", ");
            Err(format!("{} has to be one of {names}", self.name))
         },
      }
   }

   fn convert(&self, value: Value) -> Result<Value, String> {
      match (self.kind, value) {
         (kind, value) if value.kind() == kind => Ok(value),
         (KindOfValue::Number, Value::Integer(whole)) => Ok(Value::Number(as_number(whole))),
         (KindOfValue::Text, Value::Integer(whole)) => Ok(Value::Text(whole.to_string())),
         (KindOfValue::Mentionable, Value::Role(id) | Value::User(id)) => {
            Ok(Value::Mentionable(id))
         },
         _ => Err(format!("{} takes {}", self.name, self.kind.facts().words)),
      }
   }

   fn read(&self, text: &str) -> Result<Value, String> {
      let value = match self.kind {
         KindOfValue::Text => Some(Value::Text(text.to_owned())),
         KindOfValue::Integer => text.parse().ok().map(Value::Integer),
         KindOfValue::Number => {
            let number = text.parse().ok().filter(|number: &f64| number.is_finite());
            number.map(Value::Number)
         },
         KindOfValue::Boolean => switch(text).map(Value::Boolean),
         KindOfValue::User => mentioned(text, &["@!", "@"]).map(Value::User),
         KindOfValue::Role => mentioned(text, &["@&"]).map(Value::Role),
         KindOfValue::Channel => mentioned(text, &["#"]).map(Value::Channel),
         KindOfValue::Mentionable => mentioned(text, &["@!", "@&", "@"]).map(Value::Mentionable),
         KindOfValue::Attachment => {
            return Err(format!("{} is a file, so typing can't fill it", self.name));
         },
      };
      value.ok_or_else(|| {
         let takes = self.kind.facts().words;
         format!("{} needs {takes}, got {text:?}", self.name)
      })
   }

   fn outside(&self, value: &Value) -> Option<String> {
      let name = &self.name;
      let number = match value {
         Value::Number(number) => *number,
         Value::Integer(whole) => as_number(*whole),
         Value::Text(text) => {
            let length = u32::try_from(text.chars().count()).unwrap_or(u32::MAX);
            let short = self.min_chars.filter(|&low| length < low);
            let long = self.max_chars.filter(|&high| length > high);
            return match (short, long) {
               (Some(low), _) => {
                  Some(format!(
                     "{name} is too short, it starts at {low} characters"
                  ))
               },
               (_, Some(high)) => Some(format!("{name} is too long, it ends at {high} characters")),
               _ => None,
            };
         },
         _ => return None,
      };
      match (self.floor_value, self.ceiling_value) {
         (Some(low), _) if number < low => Some(format!("{name} can't go below {low}")),
         (_, Some(high)) if number > high => Some(format!("{name} can't go above {high}")),
         _ => None,
      }
   }
}

fn switch(text: &str) -> Option<bool> {
   let is = |words: [&str; 4]| words.iter().any(|word| word.eq_ignore_ascii_case(text));
   if is(["true", "yes", "on", "1"]) {
      return Some(true);
   }
   is(["false", "no", "off", "0"]).then_some(false)
}

fn mentioned(text: &str, signs: &[&str]) -> Option<u64> {
   let inside = text
      .strip_prefix('<')
      .and_then(|text| text.strip_suffix('>'));
   let id = inside.and_then(|inside| signs.iter().find_map(|sign| inside.strip_prefix(sign)));
   let id = id.unwrap_or(text);
   let digits = id.bytes().all(|byte| byte.is_ascii_digit());
   id.parse().ok().filter(|_| digits)
}

#[must_use]
pub fn joined(arguments: &[Argument]) -> String {
   let words = arguments.iter().map(|argument| {
      match &argument.value {
         Value::Attachment(file) => file.filename.clone(),
         Value::Boolean(on) => on.to_string(),
         Value::Channel(id) => format!("<#{id}>"),
         Value::Integer(whole) => whole.to_string(),
         Value::Mentionable(id) => id.to_string(),
         Value::Number(number) => number.to_string(),
         Value::Role(id) => format!("<@&{id}>"),
         Value::Text(text) => text.clone(),
         Value::User(id) => format!("<@{id}>"),
      }
   });
   words.collect::<Vec<_>>().join(" ")
}
