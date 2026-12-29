use std::{
   ops::Range,
   slice,
   sync::Mutex,
};

use phoenix_runtime::arguments::{
   ArgumentRule,
   ParameterKind,
   leaves,
};
use phoenix_sigs::locate::commands::{
   CommandTable,
   entry,
   option,
};

use super::suggestions;
use crate::{
   commands::{
      self,
      Entry,
   },
   host::{
      Parts,
      WORD,
   },
   switches::locked,
};

const LABEL_KEY: &str = "VELACORD_PLUGIN_COMMAND";
const LONGEST_WORD: usize = 32;
const MOST_KEPT: usize = 64;

pub struct CatalogPlugin {
   pub at:      usize,
   pub command: Entry,
   options:     usize,
}

pub struct Listing {
   pub table:    Range<usize>,
   pub commands: Vec<CatalogPlugin>,
}

impl CatalogPlugin {
   fn option(&self, address: usize) -> Option<&ArgumentRule> {
      let offset = address.checked_sub(self.options)?;
      if !offset.is_multiple_of(option::SIZE) {
         return None;
      }
      shown(&self.command.parameters).nth(offset / option::SIZE)
   }
}

impl Listing {
   pub fn named(&self, name: &str) -> Option<&CatalogPlugin> {
      self
         .commands
         .iter()
         .find(|listed| listed.command.name.eq_ignore_ascii_case(name))
   }

   pub fn starting<'a>(&self, line: &'a str) -> Option<(&CatalogPlugin, &'a str)> {
      self.commands.iter().find_map(|listed| {
         let (name, rest) = line.split_at_checked(listed.command.name.len())?;
         let ends = rest.is_empty() || rest.starts_with(char::is_whitespace);
         (ends && name.eq_ignore_ascii_case(&listed.command.name)).then_some((listed, rest))
      })
   }

   pub fn option(&self, address: usize) -> Option<(&str, &ArgumentRule)> {
      self.commands.iter().find_map(|listed| {
         let parameter = listed.option(address)?;
         Some((listed.command.name.as_str(), parameter))
      })
   }
}

pub fn shown(parameters: &[ArgumentRule]) -> impl Iterator<Item = &ArgumentRule> {
   parameters
      .iter()
      .filter(|parameter| parameter.kind != ParameterKind::Attachment)
}

pub fn suggested(command: &Entry) -> impl Iterator<Item = &ArgumentRule> {
   command
      .parameters
      .iter()
      .filter(|parameter| parameter.suggested)
}

static NOW: Mutex<Option<(u64, &'static Listing)>> = Mutex::new(None);

pub fn latest() -> Option<&'static Listing> {
   locked(&NOW).map(|(_, listing)| listing)
}

pub fn current(table: &CommandTable) -> &'static Listing {
   static KEPT: Mutex<Vec<&'static Listing>> = Mutex::new(Vec::new());
   let generation = commands::generation();
   let mut now = locked(&NOW);
   if let Some((built, listing)) = *now
      && built == generation
   {
      return listing;
   }
   let commands = listable(commands::entries(), &table.names);
   let mut kept = locked(&KEPT);
   let same = |listing: &&&Listing| {
      let known = listing.commands.iter().map(|listed| &listed.command);
      known.eq(&commands)
   };
   let known = kept.iter().find(same).copied();
   let listing = known.unwrap_or_else(|| {
      let fresh = unsafe { build(table, commands) };
      if kept.len() < MOST_KEPT {
         kept.push(fresh);
      }
      fresh
   });
   drop(kept);
   *now = Some((generation, listing));
   drop(now);
   for listed in &listing.commands {
      for parameter in suggested(&listed.command) {
         suggestions::typed(&listed.command.name, &parameter.name, "");
      }
   }
   listing
}

fn listable(entries: Vec<Entry>, taken: &[String]) -> Vec<Entry> {
   let plain = |word: &str| {
      let allowed = |byte: u8| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_');
      (1..=LONGEST_WORD).contains(&word.len()) && word.bytes().all(allowed)
   };
   let mut commands = Vec::from_iter(entries.into_iter().flat_map(split));
   commands.retain(|command| {
      let mut words = command.name.split(' ');
      let free = words
         .clone()
         .next()
         .is_some_and(|first| taken.iter().all(|name| name != first));
      free && words.all(plain)
   });
   commands
}

fn split(entry: Entry) -> Vec<Entry> {
   if entry.subcommands.is_empty() {
      return vec![entry];
   }
   let leaves = leaves(&entry.subcommands).into_iter().map(|leaf| {
      Entry {
         subcommands: Vec::new(),
         parameters:  leaf.parameters,
         description: leaf.description,
         name:        format!("{} {}", entry.name, leaf.path.join(" ")),
         plugin:      entry.plugin.clone(),
      }
   });
   leaves.collect()
}

struct Words(&'static mut [usize]);

impl Words {
   fn leaked(bytes: usize) -> Self {
      Self(Vec::leak(vec![0; bytes.div_ceil(WORD)]))
   }

   fn start(&self) -> usize {
      self.0.as_ptr().expose_provenance()
   }

   const fn bytes(&mut self) -> &mut [u8] {
      let bytes = size_of_val(self.0);
      unsafe { slice::from_raw_parts_mut(self.0.as_mut_ptr().cast(), bytes) }
   }
}

fn put_words(record: &mut [u8], at: usize, words: [usize; 2]) {
   for (place, word) in record[at..].as_chunks_mut::<WORD>().0.iter_mut().zip(words) {
      *place = word.to_ne_bytes();
   }
}

fn put_text(record: &mut [u8], at: usize, text: &str) {
   let text: &'static str = String::leak(text.to_owned());
   put_words(record, at, [text.as_ptr().expose_provenance(), text.len()]);
}

unsafe fn build(table: &CommandTable, commands: Vec<Entry>) -> &'static Listing {
   let own = table.rows.bytes();
   let discord = |at: usize, len: usize| unsafe {
      slice::from_raw_parts(std::ptr::with_exposed_provenance::<u8>(at), len)
   };
   let whole = own + commands.len() * table.rows.stride;
   let mut copy = Words::leaked(whole);
   let start = copy.start();
   let (theirs, ours) = copy.bytes().split_at_mut(own);
   theirs.copy_from_slice(discord(table.rows.start, own));
   let shrug = discord(table.shrug, table.rows.stride);
   let records = ours.chunks_exact_mut(table.rows.stride).zip(commands);
   let commands = records.map(|(record, command)| {
      let options = options(&command.parameters);
      let description = match command.description.as_str() {
         "" => &command.plugin,
         text => text,
      };
      let field = |word: usize| table.field.key_at + word * WORD;
      record.copy_from_slice(shrug);
      put_text(record, table.field.name_at, &command.name);
      put_text(record, table.field.key_at, LABEL_KEY);
      put_text(record, field(entry::ABOUT), description);
      put_words(record, field(entry::OPTIONS), [options.ptr, options.len]);
      CatalogPlugin {
         at: record.as_ptr().expose_provenance(),
         command,
         options: options.ptr,
      }
   });
   Box::leak(Box::new(Listing {
      commands: commands.collect(),
      table:    start..start + whole,
   }))
}

fn options(parameters: &[ArgumentRule]) -> Parts {
   let shown = Vec::from_iter(shown(parameters));
   if shown.is_empty() {
      return Parts::empty(WORD);
   }
   let mut list = Words::leaked(shown.len() * option::SIZE);
   let records = list
      .bytes()
      .as_chunks_mut::<{ option::SIZE }>()
      .0
      .iter_mut();
   for (record, parameter) in records.zip(&shown) {
      put_text(record, option::NAME, &parameter.name);
      put_text(record, option::LABEL_KEY, LABEL_KEY);
      put_text(record, option::ABOUT, &parameter.description);
      record[option::NEEDED] = parameter.required.into();
      record[option::NAMED] = 1;
      let kind = u32::from(parameter.kind.discord_type());
      record[option::TYPE..][..4].copy_from_slice(&kind.to_ne_bytes());
   }
   Parts {
      cap: shown.len(),
      ptr: list.start(),
      len: shown.len(),
   }
}

#[cfg(test)]
pub mod tests {
   use phoenix_runtime::arguments::{
      Subcommand,
      SubcommandKind,
   };
   use phoenix_sigs::locate::commands::{
      EntryFields,
      Rows,
   };

   use super::*;
   use crate::host::{
      peek,
      text_at,
   };

   pub fn command(name: &str, parameters: Vec<ArgumentRule>) -> Entry {
      Entry {
         name: name.to_owned(),
         description: String::new(),
         plugin: "probe".to_owned(),
         parameters,
         subcommands: Vec::new(),
      }
   }

   pub fn parameter(name: &str, kind: ParameterKind) -> ArgumentRule {
      ArgumentRule {
         name: name.to_owned(),
         kind,
         ..ArgumentRule::default()
      }
   }

   fn leaf(name: &str, parameters: Vec<ArgumentRule>) -> Subcommand {
      Subcommand {
         name:        name.to_owned(),
         description: name.to_uppercase(),
         kind:        SubcommandKind::Leaf(parameters),
      }
   }

   fn text(address: usize) -> String {
      let [start, len] = peek(address).unwrap();
      let text = unsafe { text_at(std::ptr::with_exposed_provenance(start), len) };
      text.unwrap().to_owned()
   }

   #[test]
   fn subcommands_are_listed_one_by_one() {
      let group = Subcommand {
         name:        "config".to_owned(),
         description: String::new(),
         kind:        SubcommandKind::Group(vec![leaf("show", Vec::new())]),
      };
      let file = parameter("file", ParameterKind::Attachment);
      let note = parameter("note", ParameterKind::Text);
      let entry = Entry {
         subcommands: vec![leaf("add", vec![file, note]), group],
         ..command("notes", Vec::new())
      };
      let commands = listable(vec![entry], &[]);
      let names = commands.iter().map(|command| command.name.as_str());
      assert_eq!(Vec::from_iter(names), ["notes add", "notes config show"]);
      assert_eq!(commands[0].description, "ADD");
      let options = shown(&commands[0].parameters).map(|option| option.name.as_str());
      assert_eq!(Vec::from_iter(options), ["note"]);
   }

   #[test]
   fn only_plain_and_free_names_are_listed() {
      let long = "a".repeat(LONGEST_WORD + 1);
      let names = [
         "calc", "Calc", "a b", "a  b", "shrug", "shrug me", "", &long, "x-1_y",
      ];
      let entries = names.map(|name| command(name, Vec::new()));
      let commands = listable(entries.into(), &["shrug".to_owned()]);
      let listed = commands.iter().map(|command| command.name.as_str());
      assert_eq!(Vec::from_iter(listed), ["calc", "a b", "x-1_y"]);
   }

   #[test]
   fn the_copy_keeps_discords_table_and_adds_ours() {
      const STRIDE: usize = 0x60;
      let theirs = (0..2 * STRIDE / WORD).collect::<Vec<_>>();
      let start = theirs.as_ptr().expose_provenance();
      let table = CommandTable {
         rows:   Rows {
            start,
            count: 2,
            stride: STRIDE,
         },
         field:  EntryFields {
            name_at: 0,
            key_at:  0x10,
         },
         shrug:  start + STRIDE,
         names:  Vec::new(),
         copies: Vec::new(),
      };
      let file = parameter("file", ParameterKind::Attachment);
      let size = ArgumentRule {
         required: true,
         ..parameter("size", ParameterKind::Integer)
      };
      let note = parameter("note", ParameterKind::Text);
      let commands = vec![
         command("one", Vec::new()),
         command("two", vec![file, size, note]),
      ];
      let listing = unsafe { build(&table, commands) };
      assert_eq!(listing.table.len(), 4 * STRIDE);
      let copied = peek::<{ 2 * STRIDE / WORD }>(listing.table.start).unwrap();
      assert_eq!(copied.as_slice(), theirs);

      let two = &listing.commands[1];
      assert_eq!(two.at, listing.table.start + 3 * STRIDE);
      assert_eq!(text(two.at), "two");
      assert_eq!(text(two.at + 0x10), LABEL_KEY);
      assert_eq!(text(two.at + 0x20), "probe");
      assert_eq!(peek::<2>(two.at + 0x30), Some([two.options, 2]));
      assert_eq!(peek::<1>(two.at + 0x58), Some([theirs[theirs.len() - 1]]));
      assert_eq!(peek::<2>(listing.commands[0].at + 0x30), Some([WORD, 0]));

      assert_eq!(text(two.options + option::NAME), "size");
      assert_eq!(text(two.options + option::SIZE + option::NAME), "note");
      let (name, found) = listing.option(two.options + option::SIZE).unwrap();
      assert_eq!((name, found.name.as_str()), ("two", "note"));
      assert!(listing.option(two.options + 2 * option::SIZE).is_none());
      assert!(listing.option(two.options + 1).is_none());
   }

   #[test]
   fn a_line_starts_with_a_whole_name() {
      let commands = ["calc", "notes add"].map(|name| {
         CatalogPlugin {
            at:      0,
            command: command(name, Vec::new()),
            options: 0,
         }
      });
      let listing = Listing {
         table:    0..0,
         commands: commands.into(),
      };
      let start = |line| {
         let (listed, rest) = listing.starting(line)?;
         Some((listed.command.name.as_str(), rest))
      };
      assert_eq!(start("CALC 1 + 2"), Some(("calc", " 1 + 2")));
      assert_eq!(start("calc"), Some(("calc", "")));
      assert_eq!(start("notes add text:x"), Some(("notes add", " text:x")));
      assert_eq!(start("calcs"), None);
      assert_eq!(start("cal"), None);
      assert!(listing.named("Notes Add").is_some());
      assert!(listing.named("notes").is_none());
   }
}
