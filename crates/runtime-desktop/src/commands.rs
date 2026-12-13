use std::sync::{
   Mutex,
   PoisonError,
   atomic::{
      AtomicU64,
      Ordering,
   },
};

use phoenix_runtime::arguments::{
   Parameter,
   Subcommand,
};

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
   pub name:        String,
   pub description: String,
   pub plugin:      String,
   pub parameters:  Vec<Parameter>,
   pub subcommands: Vec<Subcommand>,
}

static ENTRIES: Mutex<Vec<Entry>> = Mutex::new(Vec::new());
static WASM_ENTRIES: Mutex<Vec<(u64, Entry)>> = Mutex::new(Vec::new());
static GENERATION: AtomicU64 = AtomicU64::new(0);

pub fn generation() -> u64 {
   GENERATION.load(Ordering::Acquire)
}

pub fn sync(entries: Vec<Entry>) {
   *ENTRIES.lock().unwrap_or_else(PoisonError::into_inner) = entries;
   GENERATION.fetch_add(1, Ordering::AcqRel);
}

pub fn add_wasm(
   command: &phoenix_runtime::WasmCommand,
) -> Result<(), phoenix_runtime::CommandRefusal> {
   let js = ENTRIES.lock().unwrap_or_else(PoisonError::into_inner);
   let mut wasm = WASM_ENTRIES.lock().unwrap_or_else(PoisonError::into_inner);
   if js.iter().any(|entry| entry.name == command.name)
      || wasm.iter().any(|(_, entry)| entry.name == command.name)
   {
      return Err(phoenix_runtime::CommandRefusal::Taken);
   }
   drop(js);
   wasm.push((command.id, Entry {
      name:        command.name.clone(),
      description: command.description.clone(),
      plugin:      command.plugin.clone(),
      parameters:  command.parameters.clone().unwrap_or_default(),
      subcommands: command.subcommands.clone(),
   }));
   drop(wasm);
   GENERATION.fetch_add(1, Ordering::AcqRel);
   Ok(())
}

pub fn remove_wasm(id: u64) {
   WASM_ENTRIES
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .retain(|(entry_id, _)| *entry_id != id);
   GENERATION.fetch_add(1, Ordering::AcqRel);
}

pub fn entries() -> Vec<Entry> {
   let mut entries = ENTRIES
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .clone();
   for (_, entry) in WASM_ENTRIES
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .iter()
   {
      if !entries.iter().any(|existing| existing.name == entry.name) {
         entries.push(entry.clone());
      }
   }
   entries.sort_by(|left, right| left.name.cmp(&right.name));
   if !entries
      .iter()
      .any(|entry| entry.name == phoenix_runtime::debug::COMMAND)
   {
      entries.push(Entry {
         name:        phoenix_runtime::debug::COMMAND.to_owned(),
         description: phoenix_runtime::debug::DESCRIPTION.to_owned(),
         plugin:      "Velacord".to_owned(),
         parameters:  Vec::new(),
         subcommands: Vec::new(),
      });
   }
   entries
}
