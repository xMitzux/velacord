mod shapes;

use std::{
   sync::Arc,
   time::Duration,
};

use shapes::{
   Takes,
   as_typed,
};
use wasmtime::component::Resource;

use super::{
   Guest,
   bindings::velacord::plugin::{
      commands::{
         self,
         CommandError,
         CommandShape,
         DeclareError,
         HostCommand,
         Outcome,
      },
      types::Icon,
   },
   calls::{
      Entry,
      Registry,
      ask,
   },
   next_id,
   places,
   session::Session,
   ui::picture,
};
use crate::{
   CommandOutcome,
   CommandRefusal,
   WasmCommand,
   arguments::{
      self,
      Input,
      Invocation,
      ParameterKind,
      Run,
   },
};

pub const SUGGEST_TIMEOUT: Duration = Duration::from_secs(2);
pub const MAX_SUGGESTIONS: usize = 25;
const RUN_TIMEOUT: Duration = Duration::from_secs(10);

struct Known {
   command:  WasmCommand,
   by_shape: bool,
}

static COMMANDS: Registry<Known> = Registry::new();

pub struct Command(u64);

impl Drop for Command {
   fn drop(&mut self) {
      if COMMANDS.remove(self.0).is_some()
         && let Some(platform) = crate::platform()
      {
         platform.command_removed(self.0);
      }
   }
}

fn tidy(name: &str) -> Option<String> {
   let name = name.trim().trim_start_matches('/').to_lowercase();
   let one_word = !name.is_empty() && !name.contains(char::is_whitespace);
   one_word.then_some(name)
}

impl Guest {
   fn add_command(
      &mut self,
      tag: u32,
      name: &str,
      description: String,
      icon: Option<Icon>,
      takes: Takes,
   ) -> Result<Resource<Command>, DeclareError> {
      let platform = crate::platform().ok_or(DeclareError::NotOnThisPlatform)?;
      let name = tidy(name).filter(|name| name != crate::debug::COMMAND);
      let icon = icon.filter(|icon| self.may_show(picture(icon)).is_ok());
      let by_shape = matches!(takes, Takes::Shape(..));
      let (parameters, subcommands) = match takes {
         Takes::Text => (None, Vec::new()),
         Takes::Parameters(parameters) => (Some(parameters), Vec::new()),
         Takes::Shape(parameters, subcommands) => (Some(parameters), subcommands),
      };
      let id = next_id();
      let command = WasmCommand {
         id,
         plugin: self.plugin.name.clone(),
         name: name.ok_or(DeclareError::Taken)?,
         description,
         icon: icon.map(Into::into),
         parameters,
         subcommands,
      };
      let mut known = COMMANDS.entries();
      if known
         .iter()
         .any(|entry| entry.what.command.name == command.name)
      {
         return Err(DeclareError::Taken);
      }
      platform.command_added(&command).map_err(|refused| {
         match refused {
            CommandRefusal::Taken => DeclareError::Taken,
            CommandRefusal::NotOnThisPlatform => DeclareError::NotOnThisPlatform,
         }
      })?;
      known.push(Entry {
         id,
         target: self.target(tag),
         what: Known { command, by_shape },
      });
      drop(known);
      self
         .table
         .push(Command(id))
         .map_err(|_| DeclareError::NotOnThisPlatform)
   }
}

impl commands::Host for Guest {
   fn register(
      &mut self,
      tag: u32,
      name: String,
      description: String,
      icon: Option<Icon>,
   ) -> Result<Resource<Command>, CommandError> {
      let added = self.add_command(tag, &name, description, icon, Takes::Text);
      added.map_err(|err| {
         match err {
            DeclareError::NotOnThisPlatform => CommandError::NotOnThisPlatform,
            DeclareError::Taken | DeclareError::InvalidParameter(_) => CommandError::Taken,
         }
      })
   }

   fn declare(
      &mut self,
      tag: u32,
      name: String,
      description: String,
      icon: Option<Icon>,
      parameters: Vec<commands::Parameter>,
   ) -> Result<Resource<Command>, DeclareError> {
      let takes = Takes::parameters(parameters)?;
      self.add_command(tag, &name, description, icon, takes)
   }

   fn declare_command(
      &mut self,
      tag: u32,
      name: String,
      description: String,
      icon: Option<Icon>,
      shape: CommandShape,
   ) -> Result<Resource<Command>, DeclareError> {
      let takes = Takes::shape(shape)?;
      self.add_command(tag, &name, description, icon, takes)
   }
}

fn turn_on_suggestions(id: u64, wanted: &str) -> Result<Option<WasmCommand>, String> {
   let mut known = COMMANDS.entries();
   let command = known
      .iter_mut()
      .find(|entry| entry.id == id)
      .map(|entry| &mut entry.what.command);
   let command = command.ok_or("the command is gone")?;
   let mut parameters = command.parameters.iter_mut().flatten();
   let Some(parameter) = parameters.find(|parameter| parameter.name == wanted) else {
      return Err(format!("/{} has no parameter {wanted:?}", command.name));
   };
   if parameter.kind != ParameterKind::Text {
      return Err(format!(
         "only text parameters take suggestions, not {wanted:?}"
      ));
   }
   let new = !std::mem::replace(&mut parameter.suggested, true);
   Ok(new.then(|| command.clone()))
}

impl HostCommand for Guest {
   fn suggest(&mut self, command: Resource<Command>, parameter: String) -> Result<(), String> {
      let id = self
         .table
         .get(&command)
         .map_err(|_| "the command is gone")?
         .0;
      let platform = crate::platform().ok_or("commands are not on this platform")?;
      let Some(command) = turn_on_suggestions(id, &parameter.trim().to_lowercase())? else {
         return Ok(());
      };
      platform.command_removed(id);
      let listed = platform.command_added(&command);
      listed.map_err(|_| format!("/{} could not be listed again", command.name))
   }

   fn drop(&mut self, command: Resource<Command>) -> wasmtime::Result<()> {
      self.table.delete(command)?;
      Ok(())
   }
}

#[must_use]
pub fn has_commands() -> bool {
   COMMANDS.has(|_| true)
}

struct Found {
   session:  Arc<Session>,
   tag:      u32,
   path:     Vec<String>,
   command:  WasmCommand,
   by_shape: bool,
}

fn find(typed: &str) -> Option<Found> {
   let (name, path) = arguments::split_name(typed);
   let name = tidy(&name)?;
   let known = COMMANDS.entries();
   let entry = known.iter().find(|entry| entry.what.command.name == name)?;
   let (session, tag) = entry.target.reach()?;
   Some(Found {
      session,
      tag,
      path,
      command: entry.what.command.clone(),
      by_shape: entry.what.by_shape,
   })
}

#[must_use]
pub fn run(name: &str, input: Input<'_>, channel: Option<u64>) -> Option<CommandOutcome> {
   let Found {
      session,
      tag,
      path,
      command,
      by_shape,
   } = find(name)?;
   let run = Run::of(
      command.parameters.as_deref(),
      &command.subcommands,
      &path,
      input,
   );
   let run = match run {
      Ok(run) => run,
      Err(why) => {
         crate::toast(&format!("/{}: {why}", command.name));
         return Some(CommandOutcome::Nothing);
      },
   };
   let place = places::of(channel);
   let outcome = ask(&session, RUN_TIMEOUT, move |accessor, exports| {
      Box::pin(async move {
         let text = match run {
            Run::Text(text) => text,
            Run::Invoked(invocation) => {
               if let Some(handler) = &exports.invocations
                  && (by_shape || exports.arguments.is_none())
               {
                  return handler
                     .call_run(accessor, tag, invocation.into(), place)
                     .await;
               }
               if let Some(handler) = &exports.arguments
                  && invocation.path.is_empty()
               {
                  let arguments = invocation.arguments.into_iter().map(Into::into).collect();
                  return handler.call_run(accessor, tag, arguments, place).await;
               }
               as_typed(&invocation)
            },
         };
         match &exports.commands {
            Some(handler) => handler.call_run(accessor, tag, text, place).await,
            None => Ok(Outcome::None),
         }
      })
   });
   Some(match outcome {
      Some(Outcome::Send(text)) if !text.is_empty() => CommandOutcome::Send(text),
      Some(Outcome::Reply(reply)) if !reply.is_empty() => {
         crate::toast(&reply);
         CommandOutcome::Nothing
      },
      Some(Outcome::None | Outcome::Reply(_) | Outcome::Send(_)) | None => CommandOutcome::Nothing,
   })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suggestion {
   pub label: String,
   pub value: String,
}

fn takes_suggestions(command: &WasmCommand, path: &[String], parameter: &str) -> bool {
   let own = command.parameters.as_deref().unwrap_or_default();
   let here = arguments::parameters_at(own, &command.subcommands, path);
   here.is_some_and(|here| {
      here
         .iter()
         .any(|known| known.suggested && known.name == parameter)
   })
}

#[must_use]
pub fn suggest(
   name: &str,
   parameter: &str,
   typed: String,
   arguments: Vec<arguments::Argument>,
   channel: Option<u64>,
) -> Option<Vec<Suggestion>> {
   let Found {
      session,
      tag,
      path,
      command,
      ..
   } = find(name)?;
   if !takes_suggestions(&command, &path, parameter) {
      return None;
   }
   let place = places::of(channel);
   let parameter = parameter.to_owned();
   let offered = ask(&session, SUGGEST_TIMEOUT, move |accessor, exports| {
      Box::pin(async move {
         let offered = if let Some(handler) = &exports.option_hints {
            let invocation = Invocation { path, arguments }.into();
            handler
               .call_suggest(accessor, tag, invocation, parameter, typed, place)
               .await?
         } else if let Some(handler) = &exports.suggestions {
            let arguments = arguments.into_iter().map(Into::into).collect();
            handler
               .call_suggest(accessor, tag, parameter, typed, arguments, place)
               .await?
         } else {
            return Ok(None);
         };
         Ok(Some(offered))
      })
   });
   let offered = offered??.into_iter().take(MAX_SUGGESTIONS).map(|offer| {
      Suggestion {
         label: offer.label,
         value: offer.value,
      }
   });
   Some(offered.collect())
}

#[cfg(test)]
mod tests {
   use std::sync::Weak;

   use super::*;
   use crate::{
      arguments::{
         Parameter,
         Subcommand,
         SubcommandKind,
      },
      wasm::calls::Target,
   };

   fn parameter(name: &str, kind: ParameterKind) -> Parameter {
      Parameter {
         name: name.to_owned(),
         kind,
         ..Parameter::default()
      }
   }

   fn command(id: u64, name: &str, parameters: Vec<Parameter>) -> WasmCommand {
      WasmCommand {
         id,
         name: name.to_owned(),
         description: String::new(),
         icon: None,
         plugin: "test".to_owned(),
         parameters: Some(parameters),
         subcommands: Vec::new(),
      }
   }

   #[test]
   fn names_lose_their_slash_and_their_capitals() {
      assert_eq!(tidy(" /Roll ").as_deref(), Some("roll"));
      assert!(tidy("/").is_none() && tidy("two words").is_none());
   }

   #[test]
   fn suggestions_can_be_turned_on_once_and_only_for_text() {
      let parameters = vec![
         parameter("what", ParameterKind::Text),
         parameter("count", ParameterKind::Integer),
      ];
      let known = Known {
         command:  command(1, "wish", parameters),
         by_shape: false,
      };
      COMMANDS.add(1, Target::new(Weak::new(), 0), known);
      let turned_on = turn_on_suggestions(1, "what").unwrap().unwrap();
      assert!(takes_suggestions(&turned_on, &[], "what"));
      assert!(!takes_suggestions(&turned_on, &[], "count"));
      assert!(turn_on_suggestions(1, "what").unwrap().is_none());
      assert!(
         turn_on_suggestions(1, "count")
            .unwrap_err()
            .contains("only text")
      );
      assert_eq!(
         turn_on_suggestions(1, "x").unwrap_err(),
         "/wish has no parameter \"x\""
      );
      assert!(find("wish").is_none(), "its plugin is gone");
      COMMANDS.remove(1);
      assert_eq!(
         turn_on_suggestions(1, "what").unwrap_err(),
         "the command is gone"
      );
   }

   #[test]
   fn suggestions_are_looked_up_where_the_subcommand_is() {
      let mut hinted = parameter("text", ParameterKind::Text);
      hinted.suggested = true;
      let mut notes = command(2, "notes", Vec::new());
      notes.subcommands = vec![Subcommand {
         name:        "add".to_owned(),
         description: String::new(),
         kind:        SubcommandKind::Leaf(vec![hinted]),
      }];
      assert!(takes_suggestions(&notes, &["add".to_owned()], "text"));
      assert!(!takes_suggestions(&notes, &[], "text"));
      assert!(!takes_suggestions(&notes, &["gone".to_owned()], "text"));
   }
}
