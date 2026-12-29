mod shapes;

use std::{
   sync::Arc,
   time::Duration,
};

use wasmtime::component::Resource;

use super::{
   Guest,
   bindings::velacord::api::{
      base::Icon,
      commands::{
         Answer,
         Call,
         Form,
         Host,
         HostCommand,
      },
   },
   calls::{
      Entry,
      Registry,
      ask,
   },
   next_id,
   places,
   session::Session,
   trouble::{
      Trouble,
      platform,
   },
   ui::picture,
};
use crate::{
   CommandEnd,
   PluginCommand,
   arguments::{
      self,
      Input,
      Invocation,
      Run,
   },
};

pub const SUGGEST_TIMEOUT: Duration = Duration::from_secs(2);
pub const MAX_SUGGESTIONS: usize = 25;
const RUN_TIMEOUT: Duration = Duration::from_secs(10);

static COMMANDS: Registry<PluginCommand> = Registry::new();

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

impl Host for Guest {
   fn add(
      &mut self,
      tag: u32,
      name: String,
      about: String,
      icon: Option<Icon>,
      form: Form,
   ) -> Result<Resource<Command>, Trouble> {
      let (parameters, subcommands) = shapes::checked(form).map_err(|why| {
         log::warn!("[{}] /{name}: {why}", self.plugin.name);
         Trouble::Invalid
      })?;
      let platform = platform()?;
      let name = tidy(&name).filter(|name| name != crate::debug::COMMAND);
      let icon = icon.filter(|icon| self.may_show(picture(icon)).is_ok());
      let id = next_id();
      let command = PluginCommand {
         id,
         plugin: self.plugin.name.clone(),
         name: name.ok_or(Trouble::Invalid)?,
         description: about,
         icon: icon.map(Into::into),
         parameters,
         subcommands,
      };
      let mut known = COMMANDS.entries();
      if known.iter().any(|entry| entry.what.name == command.name) {
         return Err(Trouble::Invalid);
      }
      platform.command_added(&command)?;
      known.push(Entry {
         id,
         target: self.target(tag),
         what: command,
      });
      drop(known);
      self.keep(Command(id))
   }
}

impl HostCommand for Guest {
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
   session: Arc<Session>,
   tag:     u32,
   path:    Vec<String>,
   command: PluginCommand,
}

fn find(typed: &str) -> Option<Found> {
   let (name, path) = arguments::split_name(typed);
   let name = tidy(&name)?;
   let known = COMMANDS.entries();
   let entry = known.iter().find(|entry| entry.what.name == name)?;
   let (session, tag) = entry.target.reach()?;
   Some(Found {
      session,
      tag,
      path,
      command: entry.what.clone(),
   })
}

#[must_use]
pub fn run(name: &str, input: Input<'_>, channel: Option<u64>) -> Option<CommandEnd> {
   let Found {
      session,
      tag,
      path,
      command,
   } = find(name)?;
   let run = Run::of(
      input,
      &path,
      command.parameters.as_deref(),
      &command.subcommands,
   );
   let run = match run {
      Ok(run) => run,
      Err(why) => {
         crate::toast(&format!("/{}: {why}", command.name));
         return Some(CommandEnd::Nothing);
      },
   };
   let spot = places::of(channel);
   let call = match run {
      Run::Text(words) => {
         Call {
            path: Vec::new(),
            words,
            given: Vec::new(),
            spot,
         }
      },
      Run::Invoked(Invocation { path, arguments }) => {
         Call {
            path,
            words: String::new(),
            given: arguments.into_iter().map(shapes::given).collect(),
            spot,
         }
      },
   };
   let answer = ask(&session, RUN_TIMEOUT, move |accessor, exports| {
      Box::pin(async move {
         match &exports.command {
            Some(handler) => handler.call_run(accessor, tag, call).await,
            None => Ok(Answer::Nothing),
         }
      })
   });
   Some(match answer {
      Some(Answer::Send(text)) if !text.is_empty() => CommandEnd::Send(text),
      Some(Answer::Reply(reply)) if !reply.is_empty() => {
         crate::toast(&reply);
         CommandEnd::Nothing
      },
      Some(Answer::Nothing | Answer::Reply(_) | Answer::Send(_)) | None => CommandEnd::Nothing,
   })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suggestion {
   pub label: String,
   pub value: String,
}

fn takes_suggestions(command: &PluginCommand, path: &[String], parameter: &str) -> bool {
   let own = command.parameters.as_deref().unwrap_or_default();
   let here = arguments::rules_at(own, &command.subcommands, path);
   here.is_some_and(|here| {
      here
         .iter()
         .any(|known| known.suggested && known.name == parameter)
   })
}

#[must_use]
pub fn hints_for(
   name: &str,
   channel: Option<u64>,
   arguments: Vec<arguments::Argument>,
   parameter: &str,
   typed: String,
) -> Option<Vec<Suggestion>> {
   let Found {
      session,
      tag,
      path,
      command,
   } = find(name)?;
   if !takes_suggestions(&command, &path, parameter) {
      return None;
   }
   let call = Call {
      path,
      words: String::new(),
      given: arguments.into_iter().map(shapes::given).collect(),
      spot: places::of(channel),
   };
   let field = parameter.to_owned();
   let offered = ask(&session, SUGGEST_TIMEOUT, move |accessor, exports| {
      Box::pin(async move {
         let Some(handler) = &exports.hints else {
            return Ok(None);
         };
         let hints = handler
            .call_hints(accessor, tag, call, field, typed)
            .await?;
         Ok(Some(hints))
      })
   });
   let offered = offered??.into_iter().take(MAX_SUGGESTIONS).map(|hint| {
      Suggestion {
         label: hint.label,
         value: hint.value,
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
         ArgumentRule,
         ParameterKind,
         Subcommand,
         SubcommandKind,
      },
      wasm::calls::Target,
   };

   fn parameter(name: &str, kind: ParameterKind) -> ArgumentRule {
      ArgumentRule {
         name: name.to_owned(),
         kind,
         ..ArgumentRule::default()
      }
   }

   fn command(id: u64, name: &str, parameters: Vec<ArgumentRule>) -> PluginCommand {
      PluginCommand {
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
   fn only_fields_that_want_hints_are_asked_for_them() {
      let mut what = parameter("what", ParameterKind::Text);
      what.suggested = true;
      let parameters = vec![what, parameter("count", ParameterKind::Integer)];
      let wish = command(1, "wish", parameters);
      assert!(takes_suggestions(&wish, &[], "what"));
      assert!(!takes_suggestions(&wish, &[], "count"));
      assert!(!takes_suggestions(&wish, &[], "x"));
      COMMANDS.add(1, Target::new(Weak::new(), 0), wish);
      assert!(find("wish").is_none(), "its plugin is gone");
      assert!(COMMANDS.remove(1).is_some() && COMMANDS.remove(1).is_none());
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
