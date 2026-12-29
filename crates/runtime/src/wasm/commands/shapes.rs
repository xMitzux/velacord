use crate::{
   arguments::{
      self,
      Argument,
      ArgumentRule,
      Choice,
      ParameterKind,
      Subcommand,
      SubcommandKind,
      Value,
   },
   wasm::bindings::velacord::api::commands::{
      Branch,
      Field,
      Form,
      Given,
      Literal,
      Offered,
      PickedFile,
      Step,
      Takes,
   },
};

pub(super) type Shape = (Option<Vec<ArgumentRule>>, Vec<Subcommand>);

pub(super) fn checked(form: Form) -> Result<Shape, String> {
   Ok(match form {
      Form::Words => (None, Vec::new()),
      Form::Fields(fields) => (Some(arguments::validate(parameters(fields))?), Vec::new()),
      Form::Branches(branches) => {
         let branches = branches.into_iter().map(Subcommand::from).collect();
         (Some(Vec::new()), arguments::validate_subcommands(branches)?)
      },
   })
}

fn parameters(fields: Vec<Field>) -> Vec<ArgumentRule> {
   fields.into_iter().map(ArgumentRule::from).collect()
}

impl From<Takes> for ParameterKind {
   fn from(takes: Takes) -> Self {
      match takes {
         Takes::Text => Self::Text,
         Takes::Whole => Self::Integer,
         Takes::Number => Self::Number,
         Takes::Truth => Self::Boolean,
         Takes::Person => Self::User,
         Takes::Channel => Self::Channel,
         Takes::Role => Self::Role,
         Takes::Anyone => Self::Mentionable,
         Takes::File => Self::Attachment,
      }
   }
}

impl From<Offered> for Choice {
   fn from(offered: Offered) -> Self {
      let value = match offered.value {
         Literal::Text(text) => Value::Text(text),
         Literal::Number(number) => Value::Number(number),
         Literal::Whole(number) => Value::Integer(number),
      };
      Self {
         name: offered.name,
         value,
      }
   }
}

impl From<Field> for ArgumentRule {
   fn from(field: Field) -> Self {
      Self {
         kind:          field.takes.into(),
         name:          field.name,
         description:   field.about,
         required:      field.needed,
         suggested:     field.hints,
         choices:       field.offers.into_iter().map(Into::into).collect(),
         floor_value:   field.least,
         ceiling_value: field.most,
         min_chars:     field.shortest,
         max_chars:     field.longest,
         channel_types: field.channel_kinds,
      }
   }
}

impl From<Step> for Subcommand {
   fn from(step: Step) -> Self {
      Self {
         kind:        SubcommandKind::Leaf(parameters(step.fields)),
         name:        step.name,
         description: step.about,
      }
   }
}

impl From<Branch> for Subcommand {
   fn from(branch: Branch) -> Self {
      match branch {
         Branch::Step(step) => step.into(),
         Branch::Chapter(chapter) => {
            Self {
               kind:        SubcommandKind::Group(
                  chapter.steps.into_iter().map(Self::from).collect(),
               ),
               name:        chapter.name,
               description: chapter.about,
            }
         },
      }
   }
}

pub(super) fn given(argument: Argument) -> (String, Given) {
   let value = match argument.value {
      Value::Text(text) => Given::Text(text),
      Value::Number(number) => Given::Number(number),
      Value::Integer(number) => Given::Whole(number),
      Value::Boolean(on) => Given::Truth(on),
      Value::Channel(id) => Given::Channel(id),
      Value::Role(id) => Given::Role(id),
      Value::User(id) => Given::Person(id),
      Value::Mentionable(id) => Given::Anyone(id),
      Value::Attachment(file) => {
         Given::File(PickedFile {
            name:  file.filename,
            kind:  file.content_type,
            bytes: file.bytes,
         })
      },
   };
   (argument.name, value)
}

#[cfg(test)]
mod tests {
   use super::*;
   use crate::wasm::bindings::velacord::api::commands::Chapter;

   fn field(name: &str, takes: Takes) -> Field {
      Field {
         name: name.to_owned(),
         about: String::new(),
         takes,
         needed: true,
         hints: true,
         offers: vec![Offered {
            name:  "Two".to_owned(),
            value: Literal::Whole(2),
         }],
         channel_kinds: vec![5],
         least: Some(1.0),
         most: None,
         shortest: None,
         longest: Some(9),
      }
   }

   #[test]
   fn a_field_keeps_everything_it_says() {
      let parameter = ArgumentRule::from(field("count", Takes::Whole));
      assert!(parameter.required && parameter.suggested && parameter.name == "count");
      assert_eq!(parameter.kind, ParameterKind::Integer);
      assert_eq!(
         (parameter.floor_value, parameter.max_chars),
         (Some(1.0), Some(9))
      );
      assert_eq!(parameter.choices[0].value, Value::Integer(2));
      assert_eq!(parameter.channel_types, [5]);
   }

   #[test]
   fn chapters_hold_their_steps() {
      let show = Step {
         name:   "show".to_owned(),
         about:  String::new(),
         fields: vec![field("who", Takes::Anyone)],
      };
      let chapter = Branch::Chapter(Chapter {
         name:  "config".to_owned(),
         about: String::new(),
         steps: vec![show],
      });
      let SubcommandKind::Group(inside) = Subcommand::from(chapter).kind else {
         panic!("not a group");
      };
      assert!(matches!(&inside[0].kind, SubcommandKind::Leaf(fields) if fields[0].name == "who"));
   }

   #[test]
   fn a_command_without_fields_takes_the_words_as_they_come() {
      let (parameters, subcommands) = checked(Form::Words).unwrap();
      assert!(parameters.is_none() && subcommands.is_empty());
      let (parameters, _) = checked(Form::Fields(Vec::new())).unwrap();
      assert!(parameters.is_some_and(|parameters| parameters.is_empty()));
      let why = checked(Form::Fields(vec![field("count", Takes::Whole)])).unwrap_err();
      assert!(!why.is_empty());
   }
}
