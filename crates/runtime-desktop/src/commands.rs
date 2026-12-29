use std::{
   sync::{
      Mutex,
      atomic::{
         AtomicU64,
         Ordering,
      },
   },
   thread,
};

use phoenix_runtime::{
   CommandDenied,
   CommandEnd,
   PluginCommand,
   arguments::{
      ArgumentRule,
      Input,
      Subcommand,
   },
   debug,
   wasm::{
      self,
      commands::Suggestion,
   },
};

use crate::{
   discord,
   switches::locked,
};

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
   pub plugin:      String,
   pub name:        String,
   pub description: String,
   pub parameters:  Vec<ArgumentRule>,
   pub subcommands: Vec<Subcommand>,
}

impl From<&PluginCommand> for Entry {
   fn from(command: &PluginCommand) -> Self {
      Self {
         plugin:      command.plugin.clone(),
         name:        command.name.clone(),
         description: command.description.clone(),
         parameters:  command.parameters.clone().unwrap_or_default(),
         subcommands: command.subcommands.clone(),
      }
   }
}

pub enum Outcome {
   Unknown,
   Nothing,
   Send(String),
}

static ADDED: Mutex<Vec<(u64, Entry)>> = Mutex::new(Vec::new());
static GENERATION: AtomicU64 = AtomicU64::new(0);

pub fn generation() -> u64 {
   GENERATION.load(Ordering::Acquire)
}

pub fn add(command: &PluginCommand) -> Result<(), CommandDenied> {
   put(&mut locked(&ADDED), command.id, command.into())?;
   GENERATION.fetch_add(1, Ordering::AcqRel);
   Ok(())
}

fn put(added: &mut Vec<(u64, Entry)>, id: u64, new: Entry) -> Result<(), CommandDenied> {
   if added.iter().any(|(_, known)| known.name == new.name) {
      return Err(CommandDenied::Taken);
   }
   added.push((id, new));
   Ok(())
}

pub fn remove(id: u64) {
   locked(&ADDED).retain(|(known, _)| *known != id);
   GENERATION.fetch_add(1, Ordering::AcqRel);
}

pub fn entries() -> Vec<Entry> {
   let mut entries = Vec::from_iter(locked(&ADDED).iter().map(|(_, entry)| entry.clone()));
   entries.sort_by(|one, other| one.name.cmp(&other.name));
   if entries.iter().all(|entry| entry.name != debug::COMMAND) {
      entries.push(Entry {
         name:        debug::COMMAND.to_owned(),
         description: debug::DESCRIPTION.to_owned(),
         plugin:      "Velacord".to_owned(),
         parameters:  Vec::new(),
         subcommands: Vec::new(),
      });
   }
   entries
}

pub fn typed(text: &str) -> Option<(&str, &str)> {
   let line = text.strip_prefix('/')?;
   let end = line.find(char::is_whitespace).unwrap_or(line.len());
   let (name, arguments) = line.split_at(end);
   Some((name, arguments.trim()))
}

pub fn run(name: &str, input: Input<'_>, channel: &str) -> Outcome {
   if name.eq_ignore_ascii_case(debug::COMMAND) {
      let channel = channel.to_owned();
      thread::spawn(move || debug::send(&channel));
      return Outcome::Nothing;
   }
   match wasm::commands::run(name, input, channel.parse().ok()) {
      None => Outcome::Unknown,
      Some(CommandEnd::Nothing) => Outcome::Nothing,
      Some(CommandEnd::Send(text)) => Outcome::Send(text),
   }
}

pub fn hints_for(
   (command, parameter): &(String, String),
   typed: &str,
   channel: Option<u64>,
) -> Option<Vec<Suggestion>> {
   wasm::commands::hints_for(command, channel, Vec::new(), parameter, typed.to_owned())
}

pub fn send_late(name: &str, text: String, channel: &str) {
   let Some(text) = phoenix_runtime::wasm_on_send(text, Some(channel)) else {
      return;
   };
   let body = serde_json::json!({ "content": text })
      .to_string()
      .into_bytes();
   let headers = vec![("Content-Type".to_owned(), "application/json".to_owned())];
   let sent = discord::send(
      "POST",
      &format!("/channels/{channel}/messages"),
      headers,
      body,
   );
   if let Err(error) = sent {
      log::error!("/{name}: {error}");
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn a_name_is_only_given_once() {
      let entry = |plugin: &str, name: &str| {
         Entry {
            plugin:      plugin.to_owned(),
            name:        name.to_owned(),
            description: String::new(),
            parameters:  Vec::new(),
            subcommands: Vec::new(),
         }
      };
      let mut added = Vec::new();

      assert!(put(&mut added, 1, entry("one", "calc")).is_ok());
      let again = put(&mut added, 2, entry("two", "calc"));
      assert!(matches!(again, Err(CommandDenied::Taken)));
      assert!(put(&mut added, 2, entry("two", "timer")).is_ok());
      assert_eq!(added, [
         (1, entry("one", "calc")),
         (2, entry("two", "timer"))
      ]);
   }

   #[test]
   fn a_typed_line_is_split_at_the_first_space() {
      assert_eq!(typed("/calc  1 + 2 "), Some(("calc", "1 + 2")));
      assert_eq!(typed("/calc\n1"), Some(("calc", "1")));
      assert_eq!(typed("/calc"), Some(("calc", "")));
      assert_eq!(typed("calc 1"), None);
   }
}
