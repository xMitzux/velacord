use crate::{
   arguments::{
      self,
      Invocation,
      Parameter,
      ParameterKind,
      Subcommand,
      SubcommandKind,
      Value,
   },
   wasm::bindings::velacord::plugin::commands::{
      self,
      Branch,
      ChoiceValue,
      CommandOption,
      CommandShape,
      DeclareError,
      OptionValue,
   },
};

macro_rules! kinds {
   ($from:ident: $($kind:ident)*) => {
      impl From<commands::$from> for ParameterKind {
         fn from(kind: commands::$from) -> Self {
            match kind {
               $(commands::$from::$kind => Self::$kind,)*
            }
         }
      }
   };
}

kinds!(ParameterKind: Text Integer Number Boolean User Channel Role);
kinds!(OptionKind: Text Integer Number Boolean User Channel Role Mentionable Attachment);

pub(super) enum Takes {
   Text,
   Parameters(Vec<Parameter>),
   Shape(Vec<Parameter>, Vec<Subcommand>),
}

impl Takes {
   pub(super) fn parameters(parameters: Vec<commands::Parameter>) -> Result<Self, DeclareError> {
      let parameters = parameters.into_iter().map(|given| {
         Parameter {
            kind: given.kind.into(),
            name: given.name,
            description: given.description,
            required: given.required,
            ..Parameter::default()
         }
      });
      let checked = arguments::validate(parameters.collect());
      checked
         .map(Self::Parameters)
         .map_err(DeclareError::InvalidParameter)
   }

   pub(super) fn shape(shape: CommandShape) -> Result<Self, DeclareError> {
      let checked = match shape {
         CommandShape::Options(options) => {
            arguments::validate(parameters(options)).map(|checked| Self::Shape(checked, Vec::new()))
         },
         CommandShape::Subcommands(branches) => {
            let branches = branches.into_iter().map(Subcommand::from).collect();
            arguments::validate_subcommands(branches)
               .map(|checked| Self::Shape(Vec::new(), checked))
         },
      };
      checked.map_err(DeclareError::InvalidParameter)
   }
}

fn parameters(options: Vec<CommandOption>) -> Vec<Parameter> {
   options.into_iter().map(Parameter::from).collect()
}

impl From<commands::Choice> for arguments::Choice {
   fn from(choice: commands::Choice) -> Self {
      let value = match choice.value {
         ChoiceValue::Text(text) => Value::Text(text),
         ChoiceValue::Number(number) => Value::Number(number),
         ChoiceValue::Integer(number) => Value::Integer(number),
      };
      Self {
         name: choice.name,
         value,
      }
   }
}

impl From<CommandOption> for Parameter {
   fn from(option: CommandOption) -> Self {
      Self {
         kind:          option.kind.into(),
         name:          option.name,
         description:   option.description,
         required:      option.required,
         suggested:     option.autocomplete,
         choices:       option.choices.into_iter().map(Into::into).collect(),
         min_value:     option.min_value,
         max_value:     option.max_value,
         min_length:    option.min_length,
         max_length:    option.max_length,
         channel_types: option.channel_types,
      }
   }
}

impl From<commands::Subcommand> for Subcommand {
   fn from(subcommand: commands::Subcommand) -> Self {
      Self {
         kind:        SubcommandKind::Leaf(parameters(subcommand.options)),
         name:        subcommand.name,
         description: subcommand.description,
      }
   }
}

impl From<Branch> for Subcommand {
   fn from(branch: Branch) -> Self {
      match branch {
         Branch::Subcommand(subcommand) => subcommand.into(),
         Branch::Group(group) => {
            Self {
               kind:        SubcommandKind::Group(
                  group.subcommands.into_iter().map(Self::from).collect(),
               ),
               name:        group.name,
               description: group.description,
            }
         },
      }
   }
}

impl From<arguments::Argument> for commands::Argument {
   fn from(argument: arguments::Argument) -> Self {
      let value = match argument.value {
         Value::Text(text) => commands::Value::Text(text),
         Value::Attachment(file) => commands::Value::Text(file.filename),
         Value::Number(number) => commands::Value::Number(number),
         Value::Integer(number) => commands::Value::Integer(number),
         Value::Boolean(on) => commands::Value::Boolean(on),
         Value::Channel(id) => commands::Value::Channel(id),
         Value::Role(id) => commands::Value::Role(id),
         Value::User(id) | Value::Mentionable(id) => commands::Value::User(id),
      };
      Self {
         name: argument.name,
         value,
      }
   }
}

impl From<arguments::Argument> for commands::OptionArgument {
   fn from(argument: arguments::Argument) -> Self {
      let value = match argument.value {
         Value::Text(text) => OptionValue::Text(text),
         Value::Number(number) => OptionValue::Number(number),
         Value::Integer(number) => OptionValue::Integer(number),
         Value::Boolean(on) => OptionValue::Boolean(on),
         Value::Channel(id) => OptionValue::Channel(id),
         Value::Role(id) => OptionValue::Role(id),
         Value::User(id) => OptionValue::User(id),
         Value::Mentionable(id) => OptionValue::Mentionable(id),
         Value::Attachment(file) => {
            OptionValue::Attachment(commands::File {
               bytes:        file.bytes,
               filename:     file.filename,
               content_type: file.content_type,
            })
         },
      };
      Self {
         name: argument.name,
         value,
      }
   }
}

impl From<Invocation> for commands::Invocation {
   fn from(invocation: Invocation) -> Self {
      Self {
         arguments: invocation.arguments.into_iter().map(Into::into).collect(),
         path:      invocation.path,
      }
   }
}

pub(super) fn as_typed(invocation: &Invocation) -> String {
   let mut words = invocation.path.clone();
   words.push(arguments::joined(&invocation.arguments));
   words.retain(|word| !word.is_empty());
   words.join(" ")
}

#[cfg(test)]
mod tests {
   use super::*;
   use crate::wasm::bindings::velacord::plugin::commands::OptionKind;

   fn option(name: &str, kind: OptionKind) -> CommandOption {
      CommandOption {
         name: name.to_owned(),
         description: String::new(),
         kind,
         required: true,
         choices: vec![commands::Choice {
            name:  "Two".to_owned(),
            value: ChoiceValue::Integer(2),
         }],
         min_value: Some(1.0),
         max_value: None,
         min_length: None,
         max_length: Some(9),
         channel_types: vec![5],
         autocomplete: true,
      }
   }

   #[test]
   fn an_option_keeps_everything_it_says() {
      let parameter = Parameter::from(option("count", OptionKind::Integer));
      assert!(parameter.required && parameter.suggested && parameter.name == "count");
      assert_eq!(parameter.kind, ParameterKind::Integer);
      assert_eq!(
         (parameter.min_value, parameter.max_length),
         (Some(1.0), Some(9))
      );
      assert_eq!(parameter.choices[0].value, Value::Integer(2));
      assert_eq!(parameter.channel_types, [5]);
   }

   #[test]
   fn groups_hold_their_subcommands() {
      let show = commands::Subcommand {
         name:        "show".to_owned(),
         description: String::new(),
         options:     vec![option("who", OptionKind::Mentionable)],
      };
      let group = Branch::Group(commands::SubcommandGroup {
         name:        "config".to_owned(),
         description: String::new(),
         subcommands: vec![show],
      });
      let SubcommandKind::Group(inside) = Subcommand::from(group).kind else {
         panic!("not a group");
      };
      assert!(matches!(&inside[0].kind, SubcommandKind::Leaf(options) if options[0].name == "who"));
   }

   #[test]
   fn a_picked_command_reads_like_a_typed_one() {
      let argument = |value| {
         arguments::Argument {
            name: "a".to_owned(),
            value,
         }
      };
      let invocation = |path: &[&str], arguments| {
         Invocation {
            path: path.iter().map(|&word| word.to_owned()).collect(),
            arguments,
         }
      };
      let words = vec![argument(Value::Text("hi there".to_owned()))];
      assert_eq!(
         as_typed(&invocation(&["config", "add"], words.clone())),
         "config add hi there"
      );
      assert_eq!(as_typed(&invocation(&[], words)), "hi there");
      assert_eq!(as_typed(&invocation(&["list"], Vec::new())), "list");
   }
}
