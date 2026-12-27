use std::{
   sync::{
      Mutex,
      MutexGuard,
      PoisonError,
      atomic::{
         AtomicU64,
         Ordering,
      },
   },
   thread,
};

use phoenix_runtime::{
   CommandOutcome,
   CommandRefusal,
   WasmCommand,
   arguments::{
      Input,
      Parameter,
      Subcommand,
   },
   debug,
   wasm::{
      self,
      commands::Suggestion,
   },
};

use crate::discord;

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
   pub name:        String,
   pub description: String,
   pub plugin:      String,
   pub parameters:  Vec<Parameter>,
   pub subcommands: Vec<Subcommand>,
}

pub enum Outcome {
   Unknown,
   Nothing,
   Send(String),
}

static ADDED: Mutex<Vec<(u64, Entry)>> = Mutex::new(Vec::new());
static GENERATION: AtomicU64 = AtomicU64::new(0);

fn added() -> MutexGuard<'static, Vec<(u64, Entry)>> {
   ADDED.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn generation() -> u64 {
   GENERATION.load(Ordering::Acquire)
}

pub fn add(command: &WasmCommand) -> Result<(), CommandRefusal> {
   let mut added = added();
   if added.iter().any(|(_, entry)| entry.name == command.name) {
      return Err(CommandRefusal::Taken);
   }
   let entry = Entry {
      name:        command.name.clone(),
      description: command.description.clone(),
      plugin:      command.plugin.clone(),
      parameters:  command.parameters.clone().unwrap_or_default(),
      subcommands: command.subcommands.clone(),
   };
   added.push((command.id, entry));
   drop(added);
   GENERATION.fetch_add(1, Ordering::AcqRel);
   Ok(())
}

pub fn remove(id: u64) {
   added().retain(|(known, _)| *known != id);
   GENERATION.fetch_add(1, Ordering::AcqRel);
}

pub fn entries() -> Vec<Entry> {
   let mut entries = Vec::from_iter(added().iter().map(|(_, entry)| entry.clone()));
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
      Some(CommandOutcome::Nothing) => Outcome::Nothing,
      Some(CommandOutcome::Send(text)) => Outcome::Send(text),
   }
}

pub fn suggest(
   name: &str,
   parameter: &str,
   typed: String,
   channel: Option<u64>,
) -> Option<Vec<Suggestion>> {
   wasm::commands::suggest(name, parameter, typed, Vec::new(), channel)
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
   fn a_typed_line_is_split_at_the_first_space() {
      assert_eq!(typed("/calc  1 + 2 "), Some(("calc", "1 + 2")));
      assert_eq!(typed("/calc\n1"), Some(("calc", "1")));
      assert_eq!(typed("/calc"), Some(("calc", "")));
      assert_eq!(typed("calc 1"), None);
   }
}
