use std::collections::HashSet;

use phoenix_hook::image::WORD;

use crate::{
   Found,
   index::{
      CodeMap,
      Func,
   },
   pick::Pick,
};

const LETTERS_PER_NAME: usize = 32;
const LONGEST_KEY: usize = 128;
const LONGEST_TEXT: usize = 256;

pub mod entry {
   pub const KIND: usize = 1;
   pub const ABOUT: usize = 2;
   pub const OPTIONS: usize = 4;
   pub const FLAGS: usize = 6;
}

pub mod option {
   pub const NAME: usize = 0x20;
   pub const LABEL_KEY: usize = 0x30;
   pub const ABOUT: usize = 0x40;
   pub const NEEDED: usize = 0x50;
   pub const NAMED: usize = 0x51;
   pub const CHOICES: usize = 0x53;
   pub const TYPE: usize = 0x54;
   pub const SIZE: usize = 0x58;
   pub const KINDS: std::ops::RangeInclusive<u32> = 1..=11;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Rows {
   pub start:  usize,
   pub count:  usize,
   pub stride: usize,
}

impl Rows {
   #[must_use]
   pub const fn bytes(self) -> usize {
      self.count * self.stride
   }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct EntryFields {
   pub name_at: usize,
   pub key_at:  usize,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CommandTable {
   pub rows:   Rows,
   pub field:  EntryFields,
   pub shrug:  usize,
   pub names:  Vec<String>,
   pub copies: Vec<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Anchor {
   key:       usize,
   from_name: isize,
}

pub fn command_table(ix: &CodeMap<'_>) -> Found<CommandTable> {
   let shrugs = anchors(ix, b"shrug", b"COMMAND_SHRUG_DESCRIPTION");
   let tableflips = anchors(ix, b"tableflip", b"COMMAND_TABLEFLIP_DESCRIPTION");
   let mut tables = Vec::new();
   let mut refusal = "/shrug or /tableflip is not in the data".to_owned();
   for &shrug in &shrugs {
      for &tableflip in &tableflips {
         match load_table(ix, shrug, tableflip) {
            Ok(table) => tables.push(table),
            Err(err) => refusal = err,
         }
      }
   }
   let first = tables.first().cloned().ok_or(refusal)?;
   for anchor in shrugs {
      let shrug = anchor.key.checked_sub(first.field.key_at);
      let start = shrug.and_then(|shrug| shrug.checked_sub(first.shrug - first.rows.start));
      let Some(start) = start.filter(|&start| tables.iter().all(|table| table.rows.start != start))
      else {
         continue;
      };
      let mut names = first.names.iter().enumerate();
      let alike = names.all(|(at, name)| {
         let entry = start + at * first.rows.stride;
         read_name(ix, entry + first.field.key_at, entry + first.field.name_at).as_ref()
            == Some(name)
      });
      if alike {
         tables.push(CommandTable {
            rows: Rows {
               start,
               ..first.rows
            },
            shrug: start + first.shrug - first.rows.start,
            ..first.clone()
         });
      }
   }
   if tables.len() == 1 {
      return Ok(first);
   }
   let (read, unread) = tables
      .into_iter()
      .partition::<Vec<_>, _>(|table| listing(ix, table).is_ok());
   let mut table = read
      .into_iter()
      .single("table of built-in commands that getBuiltInCommands reads")?;
   table.copies = unread.iter().map(|copy| copy.rows.start).collect();
   Ok(table)
}

fn words_at<'a>(ix: &'a CodeMap<'_>, slot: usize, longest: usize) -> Option<&'a [u8]> {
   let [text, len] = [slot, slot + WORD].map(|at| ix.image.one_word_from(at));
   let len = len.filter(|len| (1..=longest).contains(len))?;
   ix.image.read(text?, len)
}

fn anchors(ix: &CodeMap<'_>, name: &[u8], key: &[u8]) -> Vec<Anchor> {
   const REACH: isize = 0x40;
   let keys = ix.text(key).into_iter();
   let slots = keys.flat_map(|text| ix.image.words_leading_to(text));
   let slots = slots.filter(|&slot| words_at(ix, slot, LONGEST_KEY) == Some(key));
   let anchors = slots.filter_map(|key| {
      let mut around = (-REACH..=REACH).step_by(WORD);
      let from_name = around.find(|&disp| {
         let name_at = key.checked_add_signed(disp);
         name_at.and_then(|at| words_at(ix, at, LETTERS_PER_NAME)) == Some(name)
      })?;
      Some(Anchor { key, from_name })
   });
   anchors.settled()
}

fn read_name(ix: &CodeMap<'_>, key: usize, name: usize) -> Option<String> {
   let is_key = |byte: &u8| matches!(byte, b'A'..=b'Z' | b'0'..=b'9' | b'_');
   let is_name = |byte: &u8| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-');
   let key = words_at(ix, key, LONGEST_KEY)?;
   let name = words_at(ix, name, LETTERS_PER_NAME)?;
   let fits = key.iter().all(is_key) && name.iter().all(is_name);
   String::from_utf8(name.to_vec()).ok().filter(|_| fits)
}

fn load_table(ix: &CodeMap<'_>, shrug: Anchor, tableflip: Anchor) -> Found<CommandTable> {
   const LARGEST: usize = 0x100;
   const FEWEST: usize = 2;
   let width = WORD;
   let from_name = shrug.from_name;
   if from_name != tableflip.from_name {
      return Err("the names of /shrug and /tableflip sit apart from their keys".to_owned());
   }
   let name = |key: usize| read_name(ix, key, key.checked_add_signed(from_name)?);
   let [low, high] = [shrug.key.min(tableflip.key), shrug.key.max(tableflip.key)];
   let mut strides = (8..=LARGEST.min(high - low)).step_by(8);
   let walks = |stride: &usize| {
      let mut keys = (low..=high).step_by(*stride);
      (high - low).is_multiple_of(*stride) && keys.all(|key| name(key).is_some())
   };
   let stride = strides
      .find(walks)
      .ok_or("the way from /shrug to /tableflip gives no size")?;
   let mut first = low;
   while let Some(before) = first.checked_sub(stride).filter(|&key| name(key).is_some()) {
      first = before;
   }
   let keys = (first..).step_by(stride);
   let names = keys.map_while(name).collect::<Vec<_>>();
   let count = names.len();
   let keys = (first..).step_by(stride).take(count);
   let loaded = keys.clone().flat_map(|key| {
      let starts = (0..stride).step_by(width);
      starts.filter(move |back| !ix.funcs(ix.uses(key - back)).is_empty())
   });
   let key_at = loaded.leading("start of a built-in command", FEWEST)?;
   let mut kinds = HashSet::new();
   for (key, name) in keys.zip(&names) {
      check_entry(ix, key).map_err(|err| format!("/{name}: {err}"))?;
      let kind = ix.image.read(key + entry::FLAGS * width + entry::KIND, 1);
      if !kinds.insert(kind.ok_or("a command has no kind")?) {
         return Err(format!("/{name} has the kind of another command"));
      }
   }
   let shrug_at = names.iter().position(|name| name == "shrug");
   let table = first - key_at;
   Ok(CommandTable {
      rows: Rows {
         start: table,
         count,
         stride,
      },
      field: EntryFields {
         name_at: key_at
            .checked_add_signed(from_name)
            .ok_or("the names come before their commands")?,
         key_at,
      },
      shrug: table + stride * shrug_at.ok_or("the table has no /shrug")?,
      names,
      copies: Vec::new(),
   })
}

fn check_entry(ix: &CodeMap<'_>, key: usize) -> Found<()> {
   const MOST: usize = 25;
   let width = WORD;
   let is_text = |slot: usize| {
      let text = words_at(ix, slot, LONGEST_TEXT);
      text.is_some_and(|text| str::from_utf8(text).is_ok())
   };
   if !is_text(key + entry::ABOUT * width) {
      return Err("no description".to_owned());
   }
   let options = key + entry::OPTIONS * width;
   let [list, len] = [options, options + width].map(|slot| ix.image.one_word_from(slot));
   let (list, len) = list
      .zip(len)
      .filter(|&(_, len)| len <= MOST)
      .ok_or("no list of options")?;
   let is_option = |at: usize| {
      let spelled = |slot: usize, longest: usize, is_letter: fn(&u8) -> bool| {
         let text = words_at(ix, at + slot, longest);
         text.is_some_and(|text| text.iter().all(|byte| is_letter(byte) || *byte == b'_'))
      };
      let kind = ix.image.read_u32(at + option::TYPE);
      let flags = ix.image.read(at + option::NEEDED, 2);
      spelled(option::NAME, LETTERS_PER_NAME, u8::is_ascii_lowercase)
         && spelled(option::LABEL_KEY, LONGEST_KEY, u8::is_ascii_uppercase)
         && is_text(at + option::ABOUT)
         && kind.is_some_and(|kind| option::KINDS.contains(&kind))
         && flags.is_some_and(|flags| flags.iter().all(|flag| *flag <= 1))
   };
   let odd = (0..len).find(|at| !is_option(list + at * option::SIZE));
   odd.map_or(Ok(()), |at| {
      Err(format!("option {at} has an unknown shape"))
   })
}

pub(super) fn listing<'ix>(ix: &'ix CodeMap<'_>, table: &CommandTable) -> Found<Func<'ix>> {
   let users = ix.funcs(ix.uses(table.rows.start));
   let starts = users.starts();
   let collects = |func: &Func<'_>| {
      let collect = func.calls().last().and_then(|&callee| ix.func(callee).ok());
      collect.is_some_and(|collect| {
         !starts.contains(&collect.start) && conversion_for(ix, &collect).is_some()
      })
   };
   users.filter(collects).one("getBuiltInCommands")
}

pub(super) fn conversion_for(ix: &CodeMap<'_>, collect: &Func<'_>) -> Option<usize> {
   const SHIM: usize = 0x100;
   let source = ix.source("state-core/src/builtin_commands.rs");
   let in_source = |callee: &usize| source.starts_with(*callee);
   let calls = collect.calls();
   let mut converts = calls.iter().copied().filter(in_source).settled();
   if converts.is_empty() {
      let shims = calls.iter().filter_map(|&callee| ix.func(callee).ok());
      let shims = shims.filter(|shim| shim.size() <= SHIM);
      converts = shims
         .flat_map(|shim| shim.calls())
         .filter(in_source)
         .settled();
   }
   converts.into_iter().lone()
}
