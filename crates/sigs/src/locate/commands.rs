use std::collections::HashMap;

use phoenix_hook::arm64::Insn;

use crate::{
   Found,
   index::{
      Func,
      Index,
      Isa,
      Native,
      Op,
      Reg,
      Step,
      Value,
   },
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Commands {
   pub runner:      usize,
   pub pending_get: Option<usize>,
}

const RUNNER_SOURCE: &str = "client/src/command.rs";
const POLL: usize = 0x18;
const ALIGN: usize = 0x10;

pub fn commands(ix: &Index<'_>) -> Found<Commands> {
   let runners = ix
      .source(RUNNER_SOURCE)
      .iter()
      .flat_map(|poll| future_vtables(ix, poll.start))
      .flat_map(|vtable| {
         ix.loaders(vtable..vtable + 1)
            .iter()
            .map(|func| func.start)
            .collect::<Vec<_>>()
      })
      .collect::<Vec<_>>();
   let runners = dedup(runners)
      .into_iter()
      .filter(|&runner| !ix.loaders(runner..runner + 1).is_empty())
      .collect::<Vec<_>>();
   let runner = match runners.as_slice() {
      [runner] => *runner,
      [] if ix.text(b"get_settings").is_empty() && ix.text(b"set_setting").is_empty() => {
         return Err("this build has no JSON command dispatcher".to_owned());
      },
      runners => return Err(format!("command runners: {runners:x?}")),
   };
   let getters = entries(ix, b"get_pending_reply")
      .into_iter()
      .filter_map(|entry| store_call(ix, entry))
      .collect::<Vec<_>>();
   let pending_get = match dedup(getters).as_slice() {
      [getter] => Some(*getter),
      _ => None,
   };
   Ok(Commands {
      runner,
      pending_get,
   })
}

const BUILTIN_ANCHORS: [(&[u8], &[u8]); 2] = [
   (b"shrug", b"COMMAND_SHRUG_DESCRIPTION"),
   (b"tableflip", b"COMMAND_TABLEFLIP_DESCRIPTION"),
];
const NAME_REACH: usize = 0x40;
const MAX_ENTRY: usize = 0x100;
const MAX_NAME: usize = 32;
const MAX_SHIM: usize = 0x100;
const MAX_KEY: usize = 128;
const MAX_TEXT: usize = 256;
const MAX_OPTIONS: usize = 25;

pub mod entry {
   pub const DESCRIPTION: usize = 2;
   pub const OPTIONS: usize = 4;
   pub const FLAGS: usize = 6;
   pub const KIND: usize = 1;
}

pub mod option {
   pub const SIZE: usize = 0x58;
   pub const NAME: usize = 0x20;
   pub const KEY: usize = 0x30;
   pub const DESCRIPTION: usize = 0x40;
   pub const REQUIRED: usize = 0x50;
   pub const NAMED: usize = 0x51;
   pub const CHOICES: usize = 0x53;
   pub const TYPE: usize = 0x54;
   pub const TYPES: std::ops::RangeInclusive<u32> = 1..=11;
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BuiltinTable {
   pub table:   usize,
   pub count:   usize,
   pub stride:  usize,
   pub name_at: usize,
   pub key_at:  usize,
   pub shrug:   usize,
   pub names:   Vec<String>,
   pub copies:  Vec<usize>,
}

pub fn builtin_table(ix: &Index<'_>) -> Found<BuiltinTable> {
   let [shrugs, tableflips] = BUILTIN_ANCHORS.map(|(name, key)| builtin_entry(ix, name, key));
   if shrugs.is_empty() || tableflips.is_empty() {
      return Err(format!("built-in command anchors: {:x?}", [shrugs, tableflips]));
   }
   let mut tables = Vec::new();
   let mut why = None;
   for &shrug in &shrugs {
      for &tableflip in &tableflips {
         match table_from(ix, shrug, tableflip) {
            Ok(table) => tables.push(table),
            Err(err) => why = Some(err),
         }
      }
   }
   if let Some(first) = tables.first().cloned()
      && let Ok(name_at) = isize::try_from(first.name_at)
      && let Ok(key_at) = isize::try_from(first.key_at)
   {
      for &(key, _) in &shrugs {
         let Some(shrug) = key.checked_sub(first.key_at) else {
            continue;
         };
         let Some(table) = shrug.checked_sub(first.shrug - first.table) else {
            continue;
         };
         let names = (0..first.count)
            .map(|at| {
               builtin_name(ix, table + first.key_at + at * first.stride, name_at - key_at)
            })
            .collect::<Option<Vec<_>>>();
         if tables.iter().all(|known| known.table != table)
            && names.as_ref() == Some(&first.names)
         {
            tables.push(BuiltinTable {
               table,
               shrug,
               ..first.clone()
            });
         }
      }
   }
   let built = tables.len();
   let (read, unread): (Vec<_>, Vec<_>) = tables
      .into_iter()
      .partition(|table| built == 1 || listing(ix, table).is_ok());
   match <[_; 1]>::try_from(read) {
      Ok([mut table]) => {
         table.copies = unread.iter().map(|copy| copy.table).collect();
         Ok(table)
      },
      Err(_) if built == 0 => Err(why.unwrap_or_default()),
      Err(read) => {
         Err(format!(
            "getBuiltInCommands reads {} of {built} built-in command tables",
            read.len()
         ))
      },
   }
}

fn table_from(
   ix: &Index<'_>,
   (shrug, name_at): (usize, isize),
   (tableflip, tableflip_name_at): (usize, isize),
) -> Found<BuiltinTable> {
   if name_at != tableflip_name_at {
      return Err(format!(
         "built-in command names sit at {name_at:#x} and {tableflip_name_at:#x} from their keys"
      ));
   }
   let entry = |key: usize| builtin_name(ix, key, name_at);
   let distance = shrug.abs_diff(tableflip);
   let (low, high) = (shrug.min(tableflip), shrug.max(tableflip));
   let stride = (8..=MAX_ENTRY.min(distance))
      .step_by(8)
      .find(|stride| {
         distance % stride == 0
            && (low..=high)
               .step_by(*stride)
               .all(|key| entry(key).is_some())
      })
      .ok_or("no entry size walks from /shrug to /tableflip")?;
   let first = std::iter::successors(Some(low), |key| key.checked_sub(stride))
      .take_while(|&key| entry(key).is_some())
      .last()
      .unwrap_or(low);
   let names = std::iter::successors(Some(first), |key| key.checked_add(stride))
      .map_while(entry)
      .collect::<Vec<_>>();
   let count = names.len();
   let width = ix.image.pointer_width;
   let mut scored = (0..stride)
      .step_by(width)
      .map(|back| {
         let loaded = (0..count)
            .filter(|at| {
               let start = first + at * stride - back;
               !ix.loaders(start..start + 1).is_empty()
            })
            .count();
         (loaded, back)
      })
      .collect::<Vec<_>>();
   scored.sort_unstable();
   let key_at = match scored.as_slice() {
      [.., (second, _), (best, back)] if *best >= 2 && best > second => *back,
      [(best, back)] if *best >= 2 => *back,
      _ => return Err(format!("no entry start is loaded: {scored:x?}")),
   };
   let table = first - key_at;
   let name_at = key_at
      .checked_add_signed(name_at)
      .ok_or("an entry's name sits before its start")?;
   for (at, name) in names.iter().enumerate() {
      builtin_fields(ix, first + at * stride).map_err(|err| format!("built-in {name:?}: {err}"))?;
   }
   let kinds = (0..count)
      .filter_map(|at| {
         ix.image
            .read(first + at * stride + entry::FLAGS * width + entry::KIND, 1)
      })
      .map(|kind| kind[0])
      .collect::<std::collections::HashSet<_>>();
   if kinds.len() != count {
      return Err(format!("built-in kinds repeat: {kinds:x?}"));
   }
   let shrug = names
      .iter()
      .position(|name| name == "shrug")
      .map(|at| table + at * stride)
      .ok_or("no /shrug entry")?;
   Ok(BuiltinTable {
      table,
      count,
      stride,
      name_at,
      key_at,
      shrug,
      names,
      copies: Vec::new(),
   })
}

fn builtin_fields(ix: &Index<'_>, key: usize) -> Found<()> {
   let width = ix.image.pointer_width;
   read_slice(ix, key + entry::DESCRIPTION * width, MAX_TEXT)
      .filter(|text| std::str::from_utf8(text).is_ok())
      .ok_or("no description")?;
   let options = key + entry::OPTIONS * width;
   let (Some(list), Some(len)) = (
      ix.image.read_usize(options),
      ix.image.read_usize(options + width),
   ) else {
      return Err("no options".to_owned());
   };
   if len > MAX_OPTIONS {
      return Err(format!("{len} options"));
   }
   for at in 0..len {
      let item = list + at * option::SIZE;
      let name = read_slice(ix, item + option::NAME, MAX_NAME).ok_or("an option has no name")?;
      let key = read_slice(ix, item + option::KEY, MAX_KEY).ok_or("an option has no key")?;
      let text =
         read_slice(ix, item + option::DESCRIPTION, MAX_TEXT).ok_or("an option has no text")?;
      let kind = ix.image.read_u32(item + option::TYPE);
      let flags = ix.image.read(item + option::REQUIRED, 2);
      let fits = name
         .iter()
         .all(|&byte| byte.is_ascii_lowercase() || byte == b'_')
         && key
            .iter()
            .all(|&byte| byte.is_ascii_uppercase() || byte == b'_')
         && std::str::from_utf8(text).is_ok()
         && kind.is_some_and(|kind| option::TYPES.contains(&kind))
         && flags.is_some_and(|flags| flags.iter().all(|&flag| flag <= 1));
      if !fits {
         return Err(format!(
            "option {:?} is not shaped as expected",
            String::from_utf8_lossy(name)
         ));
      }
   }
   Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Callee {
   pub func:    usize,
   pub slot_x8: bool,
}

impl Callee {
   fn of(ix: &Index<'_>, func: &Func<'_>) -> Self {
      Self {
         func:    func.start,
         slot_x8: slot_in_x8(ix, func),
      }
   }

   fn slot(self, ix: &Index<'_>) -> Found<Reg> {
      if self.slot_x8 {
         ix.isa.slot()
      } else {
         ix.isa.arg(0)
      }
      .ok_or_else(|| "no return slot register".to_owned())
   }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BuiltinCode {
   pub collect:      Callee,
   pub convert:      Callee,
   pub matcher:      Callee,
   pub by_id:        Callee,
   pub takes_state:  bool,
   pub command_size: usize,
   pub id_at:        usize,
   #[serde(default)]
   pub extra_args:   bool,
}

pub const LOOKUP_ARGS: usize = 7;
pub const LOOKUP_EXTRA_ARGS: usize = LOOKUP_ARGS + 2;

pub fn builtin_code(ix: &Index<'_>, table: &BuiltinTable) -> Found<BuiltinCode> {
   let listing = listing(ix, table)?;
   let collect = ix.func(
      *listing
         .calls()
         .last()
         .ok_or("getBuiltInCommands calls nothing")?,
   )?;
   let collected = collect.calls();
   let convert = ix.func(convert_of(ix, &collect).ok_or("no built-in command convert")?)?;
   let matcher = ix
      .loaders(table.table..table.table + 1)
      .filter(|func| func.start != listing.start && func.calls().contains(&convert.start))
      .one("built-in command matcher")?;
   let command_size = matched_layout(&matcher.flat_steps())?;
   let matcher = Callee::of(ix, &matcher);
   let id_at = id_field(ix, matcher, command_size)?;
   let by_id = ix
      .funcs(ix.call_sites(convert.start))
      .filter(|func| {
         ![collect.start, matcher.func].contains(&func.start) && !collected.contains(&func.start)
      })
      .one("built-in command by id")?;
   let extra_args = reached_arity(ix, &ix.func(matcher.func)?) == Some(LOOKUP_EXTRA_ARGS);
   let matched_args = if extra_args {
      LOOKUP_EXTRA_ARGS
   } else {
      LOOKUP_ARGS
   };
   for (func, most, what) in [
      (collect.start, 2, "collect"),
      (convert.start, 5, "convert"),
      (matcher.func, matched_args, "matcher"),
      (by_id.start, LOOKUP_ARGS, "lookup by id"),
   ] {
      at_most(ix, func, most, what)?;
   }
   let takes_state = entry_second(ix, &convert, table.key_at)?;
   Ok(BuiltinCode {
      collect: Callee::of(ix, &collect),
      convert: Callee::of(ix, &convert),
      takes_state,
      matcher,
      by_id: Callee::of(ix, &by_id),
      command_size,
      id_at,
      extra_args,
   })
}

fn entry_second(ix: &Index<'_>, convert: &Func<'_>, key_at: usize) -> Found<bool> {
   const APART: isize = 1 << 30;
   let key_at = isize::try_from(key_at).map_err(|err| err.to_string())?;
   let width = isize::try_from(ix.image.pointer_width).map_err(|err| err.to_string())?;
   let first = usize::from(!slot_in_x8(ix, convert));
   let arg = |n: usize| ix.isa.arg(n).ok_or("no argument register");
   let steps = crate::locate::seeded_steps(ix, convert.flat_steps(), &[
      (arg(first)?, 0),
      (arg(first + 1)?, APART),
   ]);
   let regs = crate::locate::regs_of(ix, &steps);
   let read = steps
      .iter()
      .zip(&regs)
      .flat_map(|(step, regs)| {
         let (base, offset, words) = match step.op {
            Op::Load { base, offset, .. } => (base, offset, 1),
            Op::LoadPair { base, offset, .. } => (base, offset, 2),
            _ => return Vec::new(),
         };
         crate::locate::arg_offset(regs[usize::from(base)])
            .map(|at| (0..words).map(|word| at + offset + word * width).collect())
            .unwrap_or_default()
      })
      .collect::<std::collections::HashSet<isize>>();
   let keyed = |start: isize| (0..2).all(|word| read.contains(&(start + key_at + word * width)));
   match (keyed(0), keyed(APART)) {
      (true, false) => Ok(false),
      (false, true) => Ok(true),
      found => Err(format!("built-in command convert reads its entry from {found:?}")),
   }
}

fn listing<'ix>(ix: &'ix Index<'_>, table: &BuiltinTable) -> Found<Func<'ix>> {
   let loaders = ix.loaders(table.table..table.table + 1);
   let starts = loaders.iter().map(|func| func.start).collect::<Vec<_>>();
   loaders
      .filter(|func| {
         func.calls().last().is_some_and(|&collect| {
            !starts.contains(&collect)
               && ix
                  .func(collect)
                  .is_ok_and(|collect| convert_of(ix, &collect).is_some())
         })
      })
      .one("getBuiltInCommands")
}

fn convert_of(ix: &Index<'_>, collect: &Func<'_>) -> Option<usize> {
   let converts = ix
      .source("state-core/src/builtin_commands.rs")
      .iter()
      .map(|func| func.start)
      .collect::<Vec<_>>();
   let calls = collect.calls();
   let direct = calls
      .iter()
      .copied()
      .filter(|call| converts.contains(call))
      .collect::<Vec<_>>();
   let found = if direct.is_empty() {
      calls
         .iter()
         .filter_map(|&call| ix.func(call).ok().filter(|shim| shim.size() <= MAX_SHIM))
         .flat_map(|shim| shim.calls())
         .filter(|call| converts.contains(call))
         .collect()
   } else {
      direct
   };
   match dedup(found).as_slice() {
      [convert] => Some(*convert),
      _ => None,
   }
}

fn id_field(ix: &Index<'_>, matcher: Callee, command_size: usize) -> Found<usize> {
   let width = isize::try_from(ix.image.pointer_width).map_err(|err| err.to_string())?;
   let size = isize::try_from(command_size).map_err(|err| err.to_string())?;
   let slot = matcher.slot(ix)?;
   let mut found = Vec::new();
   for caller in ix.funcs(ix.call_sites(matcher.func)).iter() {
      let steps = caller.flat_steps();
      for (at, _) in steps
         .iter()
         .enumerate()
         .filter(|(_, step)| step.op == Op::Call(matcher.func))
      {
         let Some((base, out)) = steps[..at].iter().rev().find_map(|step| {
            match step.op {
               Op::Offset { reg, base, offset } if reg == slot => Some((base, offset)),
               _ => None,
            }
         }) else {
            continue;
         };
         let loaded = steps[at + 1..]
            .iter()
            .take_while(|step| !matches!(step.op, Op::Call(_)))
            .filter_map(|step| {
               match step.op {
                  Op::Load {
                     base: from, offset, ..
                  }
                  | Op::LoadPair {
                     base: from, offset, ..
                  } if from == base => Some(offset - out),
                  _ => None,
               }
            })
            .filter(|&field| field >= width && field < size)
            .min();
         if let Some(field) = loaded {
            found.push(field - width);
         }
      }
   }
   match dedup(found).as_slice() {
      [id] => usize::try_from(*id).map_err(|err| err.to_string()),
      ids => Err(format!("built-in command ids at {ids:x?}")),
   }
}

fn matched_layout(steps: &[Step]) -> Found<usize> {
   const SECTION: isize = 0x18;
   let imms = steps
      .iter()
      .filter_map(|step| {
         match step.op {
            Op::Imm { value, .. } => isize::try_from(value).ok(),
            _ => None,
         }
      })
      .collect::<std::collections::HashSet<_>>();
   let stored = |base: Reg, offset: isize, size: u8| {
      steps.iter().any(|step| {
         matches!(step.op, Op::Store { base: at, offset: to, size: width, .. }
            if at == base && to == offset && width == size)
      })
   };
   let sizes = steps
      .iter()
      .filter_map(|step| {
         let Op::Store {
            base,
            offset,
            size: 1,
            ..
         } = step.op
         else {
            return None;
         };
         (offset > SECTION
            && imms.contains(&offset)
            && imms.contains(&(offset - SECTION))
            && stored(base, offset + 8, 8)
            && stored(base, offset + 16, 8))
         .then(|| usize::try_from(offset - SECTION).ok())
         .flatten()
      })
      .collect::<std::collections::HashSet<_>>();
   let sizes = if sizes.is_empty() {
      inlined_layout(steps)
   } else {
      sizes
   };
   match sizes.into_iter().collect::<Vec<_>>().as_slice() {
      [size] => Ok(*size),
      sizes => Err(format!("built-in match layouts: {sizes:x?}")),
   }
}

fn inlined_layout(steps: &[Step]) -> std::collections::HashSet<usize> {
   const SECTION: isize = 0x18;
   const WORD: isize = 8;
   let stores = |base: Reg, offset: isize| {
      steps.iter().any(|step| {
         match step.op {
            Op::Store { base: at, offset: to, .. }
            | Op::VecStore { base: at, offset: to, .. } => at == base && to == offset,
            Op::VecStorePair {
               base: at,
               offset: to,
               size,
               ..
            } => at == base && (to..to + 2 * isize::from(size)).contains(&offset),
            _ => false,
         }
      })
   };
   steps
      .iter()
      .enumerate()
      .filter_map(|(at, step)| {
         let Op::Store {
            base,
            offset,
            size: 1,
            ..
         } = step.op
         else {
            return None;
         };
         let pair = steps[at + 1..].iter().any(|step| {
            matches!(step.op, Op::StorePair { base: to, offset: pair, size: 8, .. }
               if to == base && pair == offset + WORD)
         });
         (offset > SECTION && pair && stores(base, offset - SECTION) && stores(base, offset - WORD))
            .then(|| usize::try_from(offset - SECTION).ok())
            .flatten()
      })
      .collect()
}

pub fn submit(ix: &Index<'_>) -> Found<Callee> {
   let compose = ix.source("expressions/src/compose.rs");
   let submit = ix
      .source("client/src/ops/submit.rs")
      .filter(|func| {
         func
            .calls()
            .iter()
            .any(|&callee| compose.iter().any(|compose| compose.start == callee))
      })
      .one("composer submit")?;
   at_most(ix, submit.start, 6, "composer submit")?;
   Ok(Callee::of(ix, &submit))
}

fn slot_in_x8(ix: &Index<'_>, func: &Func<'_>) -> bool {
   const X8: Reg = 8;
   if ix.isa != Isa::Aarch64 {
      return false;
   }
   for step in func.flat_steps() {
      let reads = match step.op {
         Op::Move { src, .. } => src == X8,
         Op::Store { value, base, .. } => base == X8 || matches!(value, Value::Reg(X8)),
         Op::StorePair { values, base, .. } => base == X8 || values.contains(&X8),
         Op::Load { base, .. } | Op::Offset { base, .. } => base == X8,
         _ => false,
      };
      if reads {
         return true;
      }
      if step.writes & (1 << X8) != 0 {
         return false;
      }
   }
   false
}

fn builtin_entry(ix: &Index<'_>, name: &[u8], key: &[u8]) -> Vec<(usize, isize)> {
   let width = ix.image.pointer_width;
   let mut found = ix
      .image
      .find_data(key)
      .into_iter()
      .flat_map(|at| ix.image.pointers_to(at))
      .filter(|&slot| ix.image.read_usize(slot + width) == Some(key.len()))
      .filter_map(|slot| {
         let reach = isize::try_from(NAME_REACH).ok()?;
         (-reach..=reach)
            .step_by(width)
            .filter(|&offset| offset != 0)
            .find(|&offset| {
               slot
                  .checked_add_signed(offset)
                  .and_then(|at| read_slice(ix, at, MAX_NAME))
                  == Some(name)
            })
            .map(|offset| (slot, offset))
      })
      .collect::<Vec<_>>();
   found.sort_unstable();
   found.dedup();
   found
}

fn builtin_name(ix: &Index<'_>, key: usize, name_at: isize) -> Option<String> {
   let is_key = |text: &[u8]| {
      text
         .iter()
         .all(|&byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_')
   };
   read_slice(ix, key, MAX_KEY).filter(|text| is_key(text))?;
   let name = read_slice(ix, key.checked_add_signed(name_at)?, MAX_NAME)?;
   let is_name = name.iter().all(|&byte| {
      byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-' || byte == b'_'
   });
   is_name.then(|| String::from_utf8_lossy(name).into_owned())
}

fn read_slice<'a>(ix: &'a Index<'_>, slot: usize, max: usize) -> Option<&'a [u8]> {
   let width = ix.image.pointer_width;
   let len = ix.image.read_usize(slot + width)?;
   if len == 0 || len > max {
      return None;
   }
   ix.image.read(ix.image.read_usize(slot)?, len)
}

fn dedup<T: Ord>(mut found: Vec<T>) -> Vec<T> {
   found.sort_unstable();
   found.dedup();
   found
}

fn future_vtables(ix: &Index<'_>, poll: usize) -> Vec<usize> {
   ix.image
      .pointers_to(poll)
      .into_iter()
      .filter_map(|slot| slot.checked_sub(POLL))
      .filter(|&vtable| {
         ix.image
            .read_usize(vtable + ALIGN)
            .is_some_and(|align| align.is_power_of_two() && align <= 64)
      })
      .collect()
}

fn entries(ix: &Index<'_>, name: &[u8]) -> Vec<usize> {
   ix.image
      .find_data(name)
      .into_iter()
      .flat_map(|at| ix.image.pointers_to(at))
      .filter(|&row| ix.image.read_usize(row + 8) == Some(name.len()))
      .filter_map(|row| ix.image.read_usize(row + 16))
      .filter(|&entry| ix.function(entry).is_some_and(|func| func.start == entry))
      .collect()
}

fn name_at<'a>(ix: &Index<'a>, slot: usize) -> Option<&'a str> {
   let len = ix.image.read_usize(slot + 8)?;
   if len == 0 || len > MAX_KEY {
      return None;
   }
   let name = str::from_utf8(ix.image.read(ix.image.read_usize(slot)?, len)?).ok()?;
   name
      .bytes()
      .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
      .then_some(name)
}

pub fn names<'a>(ix: &Index<'a>) -> Found<Vec<&'a str>> {
   let rows = ix
      .image
      .segments
      .iter()
      .filter(|segment| !segment.executable)
      .flat_map(|segment| {
         (segment.addr.next_multiple_of(8)..segment.addr + segment.bytes.len()).step_by(8)
      })
      .filter_map(|row| {
         let name = name_at(ix, row)?;
         let entry = ix.image.read_usize(row + 16)?;
         ix.function(entry)
            .is_some_and(|func| func.start == entry)
            .then_some(name)
      });

   let session = "list_guilds";
   let variants = ix
      .image
      .find_data(session.as_bytes())
      .into_iter()
      .flat_map(|at| ix.image.pointers_to(at))
      .filter(|&slot| name_at(ix, slot) == Some(session))
      .flat_map(|slot| {
         let before = (1..)
            .map_while(move |back| slot.checked_sub(back * 16))
            .map_while(|slot| name_at(ix, slot));
         let after = (0..).map_while(move |ahead| name_at(ix, slot + ahead * 16));
         before.chain(after)
      });

   let mut names = rows.chain(variants).collect::<Vec<&str>>();
   names.sort_unstable();
   names.dedup();
   for needed in [session, "get_pending_reply"] {
      if !names.contains(&needed) {
         return Err(format!("no command named {needed}"));
      }
   }
   Ok(names)
}

fn store_call(ix: &Index<'_>, entry: usize) -> Option<usize> {
   let entry = ix.function(entry)?;
   let steps = entry.flat_steps();
   let length = copy_length(ix)?;
   let args = steps.iter().find_map(|step| {
      match step.op {
         Op::Imm { reg, value } if reg == length => isize::try_from(value).ok(),
         _ => None,
      }
   })?;
   let stores_client = steps.iter().any(|step| {
      let Op::Store {
         base,
         offset,
         size: 8,
         ..
      } = step.op
      else {
         return false;
      };
      offset == args
         || steps.iter().any(|copy| {
            matches!(copy.op, Op::Offset { base: from, offset: start, .. }
               if from == base && start + args == offset)
         })
   });
   if !stores_client {
      return None;
   }
   let vtable = steps.iter().rev().find_map(|step| {
      match step.op {
         Op::Addr { target, .. } => Some(target),
         _ => None,
      }
   })?;
   let poll = ix.function(ix.image.read_usize(vtable + POLL)?)?;
   client_call(ix, &poll, args)
}

const fn copy_length(ix: &Index<'_>) -> Option<Reg> {
   const RCX: Reg = 1;
   match ix.isa {
      Isa::X86_64 { .. } => Some(RCX),
      isa => isa.arg(2),
   }
}

fn client_call(ix: &Index<'_>, poll: &Func<'_>, client: isize) -> Option<usize> {
   let (first, second) = (ix.isa.arg(0)?, ix.isa.slot_arg(0)?);
   let mut holds = [false; 32];
   let mut at_target: HashMap<usize, [bool; 32]> = HashMap::new();
   for step in &poll.flat_steps() {
      if let Some(taken) = at_target.get(&step.at) {
         for (held, taken) in holds.iter_mut().zip(taken) {
            *held |= taken;
         }
      }
      match step.op {
         Op::Call(callee) if holds[usize::from(first)] || holds[usize::from(second)] => {
            return Some(callee);
         },
         Op::Call(_) => {
            for (reg, held) in holds.iter_mut().enumerate() {
               if ix.isa.caller_saved() & (1 << reg) != 0 {
                  *held = false;
               }
            }
         },
         Op::Branch(target) => {
            let taken = at_target.entry(target).or_insert([false; 32]);
            for (taken, held) in taken.iter_mut().zip(holds) {
               *taken |= held;
            }
         },
         Op::Load {
            reg,
            offset,
            size: 8,
            ..
         } => holds[usize::from(reg)] = offset == client,
         Op::Move { dst, src } => holds[usize::from(dst)] = holds[usize::from(src)],
         _ => {
            for (reg, held) in holds.iter_mut().enumerate() {
               if step.writes & (1 << reg) != 0 {
                  *held = false;
               }
            }
         },
      }
   }
   None
}
pub fn client_new(ix: &Index<'_>) -> Found<usize> {
   let whole = ix.spelled(b"Client::new must run on a tokio runtime");
   if !whole.is_empty() {
      return whole.one("Client::new").map(|func| func.start);
   }
   let panics = ix
      .spelled(b" must run on a tokio runtime")
      .iter()
      .map(|func| func.start)
      .collect::<Vec<usize>>();
   ix.literal(b"Client::new")
      .filter(|func| func.calls().iter().any(|callee| panics.contains(callee)))
      .one("Client::new")
      .map(|func| func.start)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Clear {
   Direct(usize),
   Handler {
      get:     Callee,
      set_at:  usize,
      call_at: usize,
   },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BuiltinRun {
   pub execute:     Callee,
   pub runner:      Callee,
   pub clear:       Clear,
   pub result_size: usize,
   pub ok_tag:      Option<u64>,
}

pub const OK_TAG: u64 = u64::MAX - 1;

fn reached_arity(ix: &Index<'_>, func: &Func<'_>) -> Option<usize> {
   let mut highest = None::<usize>;
   let mut targets = std::collections::HashSet::new();
   let mut stale = false;
   let mut ended = false;
   crate::index::flow::walk(
      ix.isa,
      &crate::locate::framed_steps(func),
      |_, step, vals| {
         if targets.contains(&step.at) {
            stale = false;
         } else if ended {
            stale = true;
         }
         ended = matches!(step.op, Op::Ret | Op::Jump(_)) || crate::index::flow::jumps_away(step);
         match step.op {
            Op::Branch(target) | Op::Jump(target) if !stale => {
               targets.insert(target);
            },
            Op::Load { base, offset, .. } if !stale => {
               if let crate::index::flow::Val::Stack(at) = vals[usize::from(base)] {
                  highest = highest.max(crate::locate::stack_arg(ix, at + offset));
               }
            },
            _ => {},
         }
      },
   );
   highest.map(|arg| arg + 1)
}

fn at_most(ix: &Index<'_>, func: usize, most: usize, what: &str) -> Found<()> {
   let func = ix.func(func)?;
   match reached_arity(ix, &func) {
      Some(arity) if arity > most => {
         Err(format!(
            "the built-in command {what} at {:#x} takes {arity} arguments, not {most}",
            func.start
         ))
      },
      _ => Ok(()),
   }
}

const OPTION_NAMES: [&[u8]; 2] = [b"delete_messages", b"new_nick"];
const EXECUTE_MIN: usize = 1500;
const THUNK: usize = 4;
const LEAVE: u64 = 1;
const SCHEDULE: u64 = 9;
const PICKERS: u64 = 10;

pub fn builtin_run(ix: &Index<'_>, code: &BuiltinCode) -> Found<BuiltinRun> {
   let matcher = code.matcher.func;
   let calls_matcher = |func: usize| {
      ix.function(func)
         .is_some_and(|func| func.calls().contains(&matcher))
   };
   let looks_up = |resolver: &Func<'_>| {
      resolver.calls().iter().any(|&callee| {
         calls_matcher(callee)
            || code.extra_args
               && ix
                  .function(callee)
                  .is_some_and(|callee| callee.calls().into_iter().any(calls_matcher))
      })
   };
   let [first, second] = OPTION_NAMES.map(|name| ix.literal(name));
   let execute = first
      .and(&second)
      .filter(|func| func.size() >= EXECUTE_MIN)
      .filter(|func| {
         let callers = func.callers();
         callers.iter().count() == 1 && callers.iter().all(&looks_up)
      })
      .one("built-in command executor")?;
   if ix.isa != Isa::Aarch64 && crate::locate::stack_arity(ix, &execute) != Some(7) {
      return Err("the built-in command executor's arguments changed".into());
   }
   let resolver = execute.callers().one("built-in command resolver")?;
   let execute = Callee::of(ix, &execute);
   let (result_size, wrapped) = result_layout(ix, execute)?;
   let thunks = ix
      .funcs(ix.call_sites(resolver.start))
      .iter()
      .filter(|func| func.start != resolver.start && func.size() <= THUNK)
      .map(|func| func.start)
      .collect::<Vec<_>>();
   let mut runners = Vec::new();
   for called in std::iter::once(resolver.start).chain(thunks) {
      for caller in ix.funcs(ix.call_sites(called)).iter() {
         if let Some(clear) = clears(ix, &caller.flat_steps(), &[called, resolver.start]) {
            runners.push((Callee::of(ix, caller), clear));
         }
      }
   }
   let [(runner, clear)] = runners.as_slice() else {
      return Err(format!("built-in command runners: {runners:x?}"));
   };
   let action_at = resolver_action_at(ix, &resolver)?;
   if action_at != if wrapped { 8 } else { 0 } {
      return Err(format!(
         "the built-in command executor wraps its result: {wrapped}, the resolver's actions are \
          at {action_at:#x}"
      ));
   }
   at_most(ix, runner.func, 6, "runner")?;
   if let Clear::Direct(clear) = *clear {
      at_most(ix, clear, 3, "draft clear")?;
   }
   Ok(BuiltinRun {
      execute,
      runner: *runner,
      clear: *clear,
      result_size,
      ok_tag: wrapped.then_some(OK_TAG),
   })
}

fn clears(ix: &Index<'_>, steps: &[Step], resolver: &[usize]) -> Option<Clear> {
   const NEAR: usize = 6;
   let after = steps
      .iter()
      .position(|step| matches!(step.op, Op::Call(called) if resolver.contains(&called)))?;
   let regs = crate::locate::regs_of(ix, steps);
   let compares = |at: usize, value: u64| {
      steps[at..]
         .iter()
         .take(NEAR)
         .position(|step| matches!(step.op, Op::Cmp { value: seen, .. } if seen == value))
         .map(|from| at + from)
   };
   let pickers = after
      + steps[after..]
         .iter()
         .position(|step| matches!(step.op, Op::Cmp { value: PICKERS, .. }))?;
   let mut found = (pickers..steps.len())
      .filter(|&at| matches!(steps[at].op, Op::Cmp { value: LEAVE, .. }))
      .filter(|&leave| compares(leave + 1, SCHEDULE).is_some())
      .filter_map(|leave| {
         let from = leave.saturating_sub(NEAR).max(pickers);
         (from..leave)
            .find_map(|at| {
               match steps[at].op {
                  Op::Call(clear) if !dispatches(ix, clear) => Some(Clear::Direct(clear)),
                  _ => None,
               }
            })
            .or_else(|| clear_handler(ix, steps, &regs, pickers, leave))
      })
      .collect::<Vec<_>>();
   found.dedup();
   match found.as_slice() {
      [clear] => Some(*clear),
      _ => None,
   }
}

fn dispatches(ix: &Index<'_>, func: usize) -> bool {
   const JUMP: usize = 4;
   ix.function(func)
      .is_none_or(|func| func.size() <= JUMP && func.calls().is_empty())
}

fn clear_handler(
   ix: &Index<'_>,
   steps: &[Step],
   regs: &[crate::index::flow::Regs],
   pickers: usize,
   leave: usize,
) -> Option<Clear> {
   const BLOCK: usize = 20;
   const LARGEST: isize = 0x80;
   let slot = |at: usize, base: Reg, offset: isize| {
      match regs[at][usize::from(base)] {
         crate::index::flow::Val::Stack(slot) => Some(slot + offset),
         _ => None,
      }
   };
   let (at, get) = (leave.saturating_sub(BLOCK).max(pickers)..leave)
      .rev()
      .find_map(|at| {
         match steps[at].op {
            Op::Call(get) if !dispatches(ix, get) => Some((at, get)),
            _ => None,
         }
      })?;
   let get = Callee::of(ix, &ix.func(get).ok()?);
   let crate::index::flow::Val::Stack(out) = regs[at][usize::from(get.slot(ix).ok()?)] else {
      return None;
   };
   let within = |at: usize, base: Reg, offset: isize| {
      slot(at, base, offset)
         .map(|slot| slot - out)
         .filter(|offset| (0..LARGEST).contains(offset))
   };
   let (mut set_at, mut call_at) = (None, None);
   for at in at + 1..leave {
      let read = match steps[at].op {
         Op::CmpMem {
            base,
            offset,
            size: 8,
            value: 0,
         } => {
            set_at = set_at.or(within(at, base, offset));
            continue;
         },
         Op::Load {
            base,
            offset,
            size: 8,
            ..
         } => within(at, base, offset),
         Op::Other => {
            crate::locate::x86_memory(ix, &steps[at])
               .filter(|&(.., size)| size == 8)
               .and_then(|(base, offset, _)| within(at, base, offset))
         },
         _ => None,
      };
      match (read, set_at) {
         (Some(read), None) if matches!(steps.get(at + 1)?.op, Op::Branch(_)) => set_at = Some(read),
         (Some(read), Some(_)) => call_at = call_at.or(Some(read)),
         _ => {},
      }
   }
   Some(Clear::Handler {
      get,
      set_at: usize::try_from(set_at?).ok()?,
      call_at: usize::try_from(call_at?).ok()?,
   })
}

fn result_layout(ix: &Index<'_>, execute: Callee) -> Found<(usize, bool)> {
   const WORD: isize = 8;
   const LEAST: usize = 5;
   let func = ix.func(execute.func)?;
   let slot = execute.slot(ix)?;
   let steps = func.flat_steps();
   let outs = moved_from(&steps, slot);
   let firsts = stored_words(ix, &steps)
      .into_iter()
      .filter(|&(_, base, offset, _)| offset == 0 && outs.contains(&base))
      .map(|(_, _, _, value)| value)
      .collect::<std::collections::HashSet<_>>();
   let (errs, wrapped) = (firsts.contains(&u64::MAX), firsts.contains(&OK_TAG));
   let mut most = 0;
   let mut stretch: HashMap<Reg, std::collections::BTreeSet<isize>> = HashMap::new();
   for step in &steps {
      let words = match step.op {
         Op::Call(_) | Op::Jump(_) | Op::Branch(_) | Op::Ret => {
            stretch.clear();
            continue;
         },
         Op::Store {
            base,
            offset,
            size: 8,
            ..
         } if outs.contains(&base) => vec![(base, offset)],
         Op::StorePair {
            base,
            offset,
            size: 8,
            ..
         } if outs.contains(&base) => vec![(base, offset), (base, offset + WORD)],
         _ => continue,
      };
      for (base, offset) in words {
         let stored = stretch.entry(base).or_default();
         stored.insert(offset);
         let run = (0..stored.len())
            .take_while(|&word| {
               isize::try_from(word).is_ok_and(|word| stored.contains(&(word * WORD)))
            })
            .count();
         most = most.max(run);
      }
   }
   let least = LEAST + usize::from(wrapped);
   if !errs || most < least {
      return Err(format!(
         "built-in command results: {most} words, an error tag {errs}, wrapped {wrapped}"
      ));
   }
   Ok((most * 8, wrapped))
}

fn resolver_action_at(ix: &Index<'_>, resolver: &Func<'_>) -> Found<isize> {
   const NEAR: usize = 3;
   let slot = Callee::of(ix, resolver).slot(ix)?;
   let steps = resolver.flat_steps();
   let outs = moved_from(&steps, slot);
   let stored = stored_words(ix, &steps)
      .into_iter()
      .filter(|&(_, base, ..)| outs.contains(&base))
      .collect::<Vec<_>>();
   let wrapped = |step: usize| {
      stored
         .iter()
         .any(|&(at, _, offset, value)| offset == 0 && value == OK_TAG && at.abs_diff(step) <= NEAR)
   };
   let at = dedup(
      stored
         .iter()
         .filter(|&&(step, _, offset, value)| {
            (value | 1) == PICKERS + 1 && (offset == 0 || offset == 8 && wrapped(step))
         })
         .map(|&(_, _, offset, _)| offset)
         .collect(),
   );
   match at[..] {
      [offset] => Ok(offset),
      _ => {
         Err(format!(
            "the built-in command resolver stores pickers at {at:x?}"
         ))
      },
   }
}

fn moved_from(steps: &[Step], slot: Reg) -> std::collections::HashSet<Reg> {
   let mut outs = std::collections::HashSet::from([slot]);
   for step in steps {
      if let Op::Move { dst, src } = step.op
         && outs.contains(&src)
      {
         outs.insert(dst);
      }
   }
   outs
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BuiltinLookup {
   pub name:      usize,
   pub analytics: usize,
}

pub fn builtin_lookup(
   ix: &Index<'_>,
   table: &BuiltinTable,
   run: &BuiltinRun,
   submit: Callee,
) -> Found<BuiltinLookup> {
   const LEAST_ENTRIES: usize = 3;
   const MOST_SIZE: usize = 2048;
   const MOST_ACCESSOR: usize = 32;
   let resolver = ix
      .func(run.execute.func)?
      .callers()
      .one("built-in command resolver")?;
   let size = table.count * table.stride;
   let starts = std::iter::once(table.table)
      .chain(table.copies.iter().copied())
      .collect::<Vec<_>>();
   let entries = |func: &Func<'_>| {
      let loaded = func.loads().into_iter().filter(|&at| {
         starts.iter().any(|&start| {
            (start..start + size).contains(&at) && (at - start).is_multiple_of(table.stride)
         })
      });
      dedup(loaded.collect()).len()
   };
   let accessor = |callee: &usize| {
      ix.function(*callee)
         .is_some_and(|callee| callee.size() <= MOST_ACCESSOR && callee.calls().is_empty())
   };
   let name = ix
      .funcs(resolver.calls())
      .filter(|func| {
         func.size() <= MOST_SIZE
            && func.calls().iter().all(accessor)
            && entries(func) >= LEAST_ENTRIES
      })
      .one("built-in command name lookup")?;
   at_most(ix, name.start, 1, "name lookup")?;
   let composes = ix.func(submit.func)?.calls();
   let resolvers = resolver.callers();
   let analytics = name
      .callers()
      .and(&resolvers)
      .filter(|func| !composes.contains(&func.start))
      .one("built-in command analytics")?;
   at_most(ix, analytics.start, 5, "analytics")?;
   Ok(BuiltinLookup {
      name:      name.start,
      analytics: analytics.start,
   })
}

const SLASH_UI: &[u8] = b"slash_ui";
const COMMAND_USED: &[u8] = b"application_command_used";
const USED_ARITY: usize = 6;
const EVENT_METHODS: usize = 4;
const NAMER_SIZE: usize = 32;

pub fn builtin_analytics(ix: &Index<'_>, lookup: &BuiltinLookup) -> Found<Callee> {
   const TRACKER: usize = 0x1000;
   let locations = ix
      .text(SLASH_UI)
      .into_iter()
      .collect::<std::collections::HashSet<_>>();
   let steps = ix.func(lookup.analytics)?.flat_steps();
   let mut sites = steps
      .iter()
      .enumerate()
      .filter(|(_, step)| matches!(step.op, Op::Addr { target, .. } if locations.contains(&target)))
      .filter_map(|(at, _)| {
         steps[at..].iter().find_map(|step| {
            match step.op {
               Op::Call(callee) => Some(callee),
               _ => None,
            }
         })
      })
      .collect::<Vec<_>>();
   sites.sort_unstable();
   sites.dedup();
   let [used] = sites[..] else {
      return Err(format!(
         "the built-in command analytics pass {SLASH_UI:?} to {} functions",
         sites.len()
      ));
   };
   let names = ix
      .text(COMMAND_USED)
      .into_iter()
      .collect::<std::collections::HashSet<_>>();
   let names_it = |method: usize| {
      crate::index::op::decode_head(ix.image, ix.isa, method, method + NAMER_SIZE, 4)
         .iter()
         .any(|step| matches!(step.op, Op::Addr { target, .. } if names.contains(&target)))
   };
   let named_by = |vtable: usize| {
      (3..3 + EVENT_METHODS).any(|slot| {
         ix.image
            .read_usize(vtable + slot * ix.image.pointer_width)
            .is_some_and(|method| ix.image.is_code(method) && names_it(method))
      })
   };
   if !reaches(ix, used, TRACKER, 3, |func| {
      func.loads().iter().any(|&at| names.contains(&at) || named_by(at))
   }) {
      return Err(format!("{used:#x} sends no application_command_used"));
   }
   at_most(ix, used, USED_ARITY, "analytics tracker")?;
   Ok(Callee::of(ix, &ix.func(used)?))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BuiltinSections {
   pub browse:       Callee,
   pub typed:        usize,
   pub item_size:    usize,
   pub section_size: usize,
   pub builtin_tag:  u64,
   pub app_tag:      u64,
   pub app_id_at:    usize,
   pub name_at:      usize,
   pub commands_at:  usize,
}

const SECTION_KEY: &[u8] = b"COMMAND_SECTION_BUILT_IN_NAME";

pub fn builtin_sections(
   ix: &Index<'_>,
   table: &BuiltinTable,
   code: &BuiltinCode,
) -> Found<BuiltinSections> {
   const STRING: usize = 0x18;
   let listing = listing(ix, table)?;
   let key = ix
      .text(SECTION_KEY)
      .into_iter()
      .flat_map(|at| ix.strs_over(at).filter(move |slot| slot.ptr == at))
      .filter(|slot| slot.len == SECTION_KEY.len())
      .map(|slot| slot.slot)
      .filter(|&slot| {
         ix.loaders(slot..slot + 1)
            .iter()
            .any(|func| func.start == code.matcher.func)
      })
      .collect::<Vec<_>>();
   let [key] = key.as_slice() else {
      return Err(format!("built-in section labels: {key:x?}"));
   };
   let users = || {
      ix.loaders(*key..*key + 1)
         .filter(|func| func.start != code.matcher.func)
   };
   let counted = |func: &Func<'_>| {
      let steps = func.flat_steps();
      let loads = steps
         .iter()
         .filter(|step| matches!(step.op, Op::Addr { target, .. } if target == *key))
         .count();
      let listed = steps
         .iter()
         .filter(|step| {
            step.op == Op::Call(listing.start) || step.op == Op::Call(code.collect.func)
         })
         .count();
      (loads, listed)
   };
   let browse = users()
      .filter(|func| counted(func) == (2, 2))
      .one("built-in command browse")?;
   let (builtin_tag, section_size) = browse_section(ix, &browse, *key)?;
   let app_tag = app_tag(&browse, builtin_tag)?;
   let item_size = code.command_size + 0x20;
   let loads_key = |func: &Func<'_>| {
      func
         .flat_steps()
         .iter()
         .any(|step| matches!(step.op, Op::Addr { target, .. } if target == *key))
   };
   let typed = ix
      .funcs(
         ix.call_sites(listing.start)
            .into_iter()
            .chain(ix.call_sites(code.collect.func)),
      )
      .filter(|func| func.start != listing.start && !loads_key(func))
      .filter(|func| {
         let callers = func.callers();
         let mut queries = callers.iter().collect::<Vec<_>>();
         queries.dedup_by_key(|query| query.start);
         let [query] = queries[..] else {
            return false;
         };
         query.start != code.matcher.func && query.start != browse.start && loads_key(query)
      })
      .filter(|func| constants(ix, func).contains(&(item_size as u64)))
      .filter(|func| reads_env_first(ix, func))
      .one("built-in typed list")?;
   at_most(ix, browse.start, 7, "list")?;
   at_most(ix, typed.start, 1, "typed list")?;
   Ok(BuiltinSections {
      browse: Callee::of(ix, &browse),
      typed: typed.start,
      item_size,
      section_size,
      builtin_tag,
      app_tag,
      app_id_at: 8,
      name_at: 0x10,
      commands_at: 0x10 + STRING,
   })
}

fn reads_env_first(ix: &Index<'_>, func: &Func<'_>) -> bool {
   let args = (0..4).filter_map(|n| ix.isa.arg(n)).collect::<Vec<_>>();
   let mut written = Vec::new();
   for step in func.flat_steps() {
      if let Op::Load { base, .. } | Op::LoadPair { base, .. } = step.op
         && args.contains(&base)
         && !written.contains(&base)
      {
         return Some(base) == ix.isa.arg(0);
      }
      written.extend(args.iter().copied().filter(|&arg| step.writes & 1 << arg != 0));
   }
   false
}

fn app_tag(browse: &Func<'_>, builtin_tag: u64) -> Found<u64> {
   const MOST_TAG: u64 = 8;
   let steps = browse.flat_steps();
   let mut tags = std::collections::BTreeSet::new();
   for (at, step) in steps.iter().enumerate() {
      match step.op {
         Op::CmpMem {
            size: 4 | 8, value, ..
         } => {
            tags.insert(value);
         },
         Op::Load {
            reg, size: 4 | 8, ..
         } => {
            let compared = steps[at + 1..].iter().take(2).find_map(|next| {
               match next.op {
                  Op::Cmp { reg: cmp, value } if cmp == reg => Some(value),
                  _ => None,
               }
            });
            tags.extend(compared);
         },
         _ => {},
      }
   }
   let tags = tags
      .into_iter()
      .filter(|&tag| tag > 0 && tag < MOST_TAG && tag != builtin_tag)
      .collect::<Vec<_>>();
   match tags.as_slice() {
      [tag] => Ok(*tag),
      _ => Err(format!("app section tags {tags:?}")),
   }
}

fn browse_section(ix: &Index<'_>, browse: &Func<'_>, key: usize) -> Found<(u64, usize)> {
   const MOST_TAG: u64 = 8;
   let steps = browse.flat_steps();
   let last = steps
      .iter()
      .rposition(|step| matches!(step.op, Op::Addr { target, .. } if target == key))
      .ok_or("browse loads no label")?;
   let (at, _, _, tag) = stored_words(ix, &steps[last..])
      .into_iter()
      .find(|&(.., tag)| tag > 0 && tag < MOST_TAG)
      .ok_or("browse stores no built-in section tag")?;
   let size = steps[last + at..]
      .iter()
      .find_map(|step| stride(ix, step).filter(|&size| size >= 0x40))
      .ok_or("browse pushes no built-in section")?;
   Ok((tag, usize::try_from(size).map_err(|err| err.to_string())?))
}

fn stored_words(ix: &Index<'_>, steps: &[Step]) -> Vec<(usize, Reg, isize, u64)> {
   const WORD: isize = 8;
   let mut held = [None::<u64>; 32];
   let mut pages = [None::<usize>; 32];
   let mut vectors = [None::<[u64; 2]>; 32];
   let mut found = Vec::new();
   let value_of =
      |held: &[Option<u64>; 32], reg: Reg| held.get(usize::from(reg)).copied().flatten();
   for (at, step) in steps.iter().enumerate() {
      match step.op {
         Op::Store {
            value: Value::Imm(value),
            base,
            offset,
            size: 8,
         } => found.push((at, base, offset, value)),
         Op::Store {
            value: Value::Reg(reg),
            base,
            offset,
            size: 8,
         } => {
            if let Some(value) = value_of(&held, reg) {
               found.push((at, base, offset, value));
            }
         },
         Op::StorePair {
            values,
            base,
            offset,
            size: 8,
         } => {
            for (word, reg) in (0..).zip(values) {
               if let Some(value) = value_of(&held, reg) {
                  found.push((at, base, offset + word * WORD, value));
               }
            }
         },
         Op::Imm { reg, value } => {
            if let Some(slot) = held.get_mut(usize::from(reg)) {
               *slot = Some(value);
            }
            continue;
         },
         Op::Addr { reg, target } => {
            if let Some(slot) = pages.get_mut(usize::from(reg)) {
               *slot = Some(target);
            }
            continue;
         },
         _ => {
            if let Native::Arm64(Insn::Other(word)) = step.native {
               q_literal(ix, word, &pages, &mut vectors, |base, offset, words| {
                  for (at_word, value) in (0..).zip(words) {
                     found.push((at, base, offset + at_word * WORD, value));
                  }
               });
            }
         },
      }
      for (reg, slot) in held.iter_mut().enumerate() {
         if step.writes & (1 << reg) != 0 {
            *slot = None;
            pages[reg] = None;
         }
      }
   }
   found
}

fn q_literal(
   ix: &Index<'_>,
   word: u32,
   pages: &[Option<usize>; 32],
   vectors: &mut [Option<[u64; 2]>; 32],
   mut stored: impl FnMut(Reg, isize, [u64; 2]),
) {
   const LDR_Q: u32 = 0x3DC0_0000;
   const STR_Q: u32 = 0x3D80_0000;
   const KIND: u32 = 0xFFC0_0000;
   let rt = (word & 31) as usize;
   let rn = (word >> 5) & 31;
   let imm = ((word >> 10) & 0xFFF) as usize * 16;
   match word & KIND {
      LDR_Q => {
         vectors[rt] = pages[rn as usize]
            .and_then(|page| ix.image.read(page + imm, 16))
            .and_then(|bytes| {
               let (words, _) = bytes.as_chunks::<8>();
               Some([
                  u64::from_le_bytes(*words.first()?),
                  u64::from_le_bytes(*words.get(1)?),
               ])
            });
      },
      STR_Q => {
         if let (Some(words), Ok(base), Ok(offset)) =
            (vectors[rt], Reg::try_from(rn), isize::try_from(imm))
         {
            stored(base, offset, words);
         }
      },
      _ => {},
   }
}

fn constants(ix: &Index<'_>, func: &Func<'_>) -> std::collections::HashSet<u64> {
   func
      .flat_steps()
      .iter()
      .filter_map(|step| {
         match step.op {
            Op::Imm { value, .. } => Some(value),
            _ => stride(ix, step),
         }
      })
      .collect()
}

fn stride(ix: &Index<'_>, step: &Step) -> Option<u64> {
   use crate::index::Native;
   match step.native {
      Native::X86(iced_x86::Mnemonic::Imul) => {
         let code = ix.image.read(step.at, usize::from(step.len))?;
         let insn = iced_x86::Decoder::new(64, code, iced_x86::DecoderOptions::NONE).decode();
         (insn.op_count() == 3)
            .then(|| insn.try_immediate(2).ok())
            .flatten()
      },
      _ => {
         match step.op {
            Op::Imm { value, .. } => Some(value),
            _ => None,
         }
      },
   }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BuiltinChoices {
   pub push:            Vec<Callee>,
   pub acc_behind:      bool,
   pub options_len_at:  usize,
   pub options_ptr_at:  usize,
   pub option_size:     usize,
   pub choices_at:      usize,
   pub choice_size:     usize,
   pub choice_value_at: usize,
}

pub const CHOICE_INTEGER: u64 = 0x8000_0000_0000_0000;
const CHOICES_AT: usize = 0x50;
const CHOICE_SIZE: u64 = 0x60;
const CHOICE_VALUE_AT: usize = 0x48;
const OPTIONS_LEN_AT: usize = 8;

fn push_args(ix: &Index<'_>, func: &Func<'_>) -> Option<bool> {
   const HEAD: usize = 64;
   let type_at = isize::try_from(option::TYPE).ok()?;
   let (mut first, mut second) = (1u32 << ix.isa.arg(0)?, 1u32 << ix.isa.arg(1)?);
   let mut behind = false;
   for step in func.head(HEAD) {
      match step.op {
         Op::Call(_) | Op::Jump(_) | Op::Branch(_) | Op::Ret => return None,
         Op::Load {
            base,
            offset,
            size: 1,
            ..
         } if offset == type_at && second & 1 << base != 0 => {
            return Some(behind);
         },
         Op::Load {
            reg,
            base,
            offset: 0,
            size: 8,
         } if first & 1 << base != 0 => {
            behind = true;
            first &= !(1 << reg);
            second &= !(1 << reg);
            continue;
         },
         Op::Move { dst, src } => {
            let carry = |set: u32| {
               if set & 1 << src != 0 {
                  set | 1 << dst
               } else {
                  set & !(1 << dst)
               }
            };
            (first, second) = (carry(first), carry(second));
            continue;
         },
         _ => {},
      }
      first &= !step.writes;
      second &= !step.writes;
   }
   None
}

pub fn builtin_choices(ix: &Index<'_>, code: &BuiltinCode) -> Found<BuiltinChoices> {
   const LARGEST: usize = 0x4000;
   let fields =
      [option::REQUIRED, option::TYPE].map(|at| isize::try_from(at).unwrap_or(isize::MAX));
   let mut pushes = Vec::new();
   reaches(ix, code.convert.func, LARGEST, 4, |func| {
      let steps = func.flat_steps();
      let reads = |field: isize| {
         steps
            .iter()
            .any(|step| matches!(step.op, Op::Load { size: 1, offset, .. } if offset == field))
      };
      if fields.iter().all(|&field| reads(field))
         && let Some(behind) = push_args(ix, func)
      {
         pushes.push((*func, behind));
      }
      false
   });
   if pushes.is_empty() {
      return Err("no built-in option push".into());
   }
   let behind = pushes
      .iter()
      .map(|&(_, behind)| behind)
      .collect::<std::collections::BTreeSet<_>>();
   let [acc_behind] = behind.into_iter().collect::<Vec<_>>()[..] else {
      return Err("built-in option pushes disagree on their accumulator".into());
   };
   let mut sizes = std::collections::BTreeSet::new();
   let mut choice_sizes = std::collections::BTreeSet::new();
   for (push, _) in &pushes {
      let found = constants(ix, push);
      let size = found
         .iter()
         .copied()
         .filter(|size| (0x100..0x400).contains(size))
         .collect::<Vec<_>>();
      let [size] = size.as_slice() else {
         return Err(format!(
            "built-in option sizes in {:#x}: {size:x?}",
            push.start
         ));
      };
      sizes.insert(*size);
      let reached = std::iter::once(found)
         .chain(
            push
               .calls()
               .into_iter()
               .filter_map(|at| ix.function(at))
               .filter(|func| func.size() <= LARGEST)
               .map(|func| constants(ix, &func)),
         )
         .flatten()
         .collect::<std::collections::HashSet<_>>();
      choice_sizes.insert(reached.contains(&CHOICE_SIZE));
   }
   let sizes = sizes.into_iter().collect::<Vec<_>>();
   let [option_size] = sizes.as_slice() else {
      return Err(format!("built-in option sizes disagree: {sizes:x?}"));
   };
   if choice_sizes.contains(&false) {
      return Err(format!(
         "a built-in option push makes no {CHOICE_SIZE:#x}-byte choices"
      ));
   }
   for (push, _) in &pushes {
      at_most(ix, push.start, 2, "option push")?;
   }
   Ok(BuiltinChoices {
      push: pushes
         .iter()
         .map(|(push, _)| Callee::of(ix, push))
         .collect(),
      acc_behind,
      options_len_at: OPTIONS_LEN_AT,
      options_ptr_at: OPTIONS_LEN_AT + 8,
      option_size: usize::try_from(*option_size).map_err(|err| err.to_string())?,
      choices_at: CHOICES_AT,
      choice_size: usize::try_from(CHOICE_SIZE).map_err(|err| err.to_string())?,
      choice_value_at: CHOICE_VALUE_AT,
   })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct OptionLayout {
   pub min_value:        Bound,
   pub max_value:        Bound,
   pub min_length:       Bound,
   pub max_length:       Bound,
   pub channel_types_at: usize,
   pub choice_number:    u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Bound {
   pub tag_at:   usize,
   pub tag_size: u8,
   pub value_at: usize,
}

const OPTION_FIELDS: [&[u8]; 9] = [
   b"min_value",
   b"max_value",
   b"min_length",
   b"max_length",
   b"channel_types",
   b"choices",
   b"required",
   b"autocomplete",
   b"type",
];

pub fn builtin_option_layout(ix: &Index<'_>, choices: &BuiltinChoices) -> Found<OptionLayout> {
   use crate::locate::serde_layout;
   const F64: Payload = Payload::Float(8);
   const U32: Payload = Payload::Int(4);
   let option = serde_layout::struct_serializer(ix, b"CommandOption", &OPTION_FIELDS)?;
   let steps = option.flat_steps();
   let at = |name: &[u8]| serde_layout::offset(ix, &steps, name);
   if at(b"choices")? != choices.choices_at {
      return Err(format!(
         "options keep choices at {:#x}, not {:#x}",
         at(b"choices")?,
         choices.choices_at
      ));
   }
   let tag_reads = tag_reads(ix, &steps)?;
   let bound = |name: &[u8], payload: Payload| -> Found<Bound> {
      let tag_at = at(name)?;
      let label = String::from_utf8_lossy(name);
      let widths = tag_reads
         .iter()
         .filter(|&&(offset, _)| offset == tag_at)
         .map(|&(_, size)| size)
         .collect::<std::collections::BTreeSet<_>>();
      let [tag_size] = widths.into_iter().collect::<Vec<_>>()[..] else {
         return Err(format!("{label}'s tag is read at several widths, or none"));
      };
      if usize::from(tag_size) != payload.size() {
         return Err(format!("{label}'s tag is {tag_size} bytes"));
      }
      let serializer = serde_layout::field_serializer(ix, &steps, name)?;
      if !reads_after_tag(ix, serializer, payload) {
         return Err(format!(
            "{label}'s serializer reads no number after its tag"
         ));
      }
      Ok(Bound {
         tag_at,
         tag_size,
         value_at: tag_at + usize::from(tag_size),
      })
   };
   Ok(OptionLayout {
      min_value:        bound(b"min_value", F64)?,
      max_value:        bound(b"max_value", F64)?,
      min_length:       bound(b"min_length", U32)?,
      max_length:       bound(b"max_length", U32)?,
      channel_types_at: at(b"channel_types")?,
      choice_number:    choice_number(ix, choices)?,
   })
}

const SHIM: usize = 0x400;

#[derive(Clone, Copy)]
enum Payload {
   Int(usize),
   Float(usize),
}

impl Payload {
   const fn size(self) -> usize {
      match self {
         Self::Int(size) | Self::Float(size) => size,
      }
   }
}

fn tag_reads(ix: &Index<'_>, steps: &[Step]) -> Found<Vec<(usize, u8)>> {
   let root = ix
      .isa
      .slot_arg(0)
      .ok_or("no serializer argument register")?;
   let seeded = crate::locate::seeded_steps(ix, steps.to_vec(), &[(root, 0)]);
   let regs = crate::locate::regs_of(ix, &seeded);
   Ok(seeded
      .iter()
      .zip(&regs)
      .filter_map(|(step, before)| {
         let (base, offset, size) = match step.op {
            Op::Load {
               base, offset, size, ..
            }
            | Op::CmpMem {
               base, offset, size, ..
            }
            | Op::TestMem {
               base, offset, size, ..
            } => (base, offset, size),
            _ => pre_indexed(ix, step)?,
         };
         let field = crate::locate::arg_offset(before[usize::from(base)])? + offset;
         Some((usize::try_from(field).ok()?, size))
      })
      .collect())
}

fn pre_indexed(ix: &Index<'_>, step: &Step) -> Option<(Reg, isize, u8)> {
   use crate::index::op::Native;
   const PRE: u32 = 1 << 11;
   const SIMD: u32 = 1 << 26;
   let Native::Arm64(phoenix_hook::arm64::Insn::Writeback {
      rn,
      imm,
      load: true,
      ..
   }) = step.native
   else {
      return None;
   };
   let word = u32::from_le_bytes(ix.image.read(step.at, 4)?.try_into().ok()?);
   (word & PRE != 0 && word & SIMD == 0).then(|| (rn, imm, 1 << (word >> 30)))
}

fn reads_after_tag(ix: &Index<'_>, serializer: usize, payload: Payload) -> bool {
   let Ok(after) = isize::try_from(payload.size()) else {
      return false;
   };
   reaches(ix, serializer, SHIM, 3, |func| {
      let steps = func.flat_steps();
      let tags = steps
         .iter()
         .filter_map(|step| {
            match step.op {
               Op::Load {
                  base, offset: 0, ..
               }
               | Op::LoadPair {
                  base, offset: 0, ..
               }
               | Op::CmpMem {
                  base, offset: 0, ..
               }
               | Op::TestMem {
                  base, offset: 0, ..
               } => Some(base),
               _ => None,
            }
         })
         .collect::<std::collections::HashSet<_>>();
      steps.iter().any(|step| {
         let read = match (payload, step.op) {
            (
               Payload::Int(width),
               Op::Load {
                  base, offset, size, ..
               },
            ) => (offset == after && usize::from(size) == width).then_some(base),
            (
               Payload::Int(width),
               Op::LoadPair {
                  base, offset, size, ..
               },
            ) => {
               let size = isize::from(size);
               (usize::try_from(size) == Ok(width) && (offset == after || offset + size == after))
                  .then_some(base)
            },
            (Payload::Float(_), _) => {
               float_load(ix, step)
                  .filter(|&(_, at)| at == after)
                  .map(|(base, _)| base)
            },
            _ => None,
         };
         read.is_some_and(|base| tags.contains(&base) && base != ix.isa.sp())
      })
   })
}

fn reaches<'ix>(
   ix: &'ix Index<'_>,
   from: usize,
   largest: usize,
   depth: usize,
   mut test: impl FnMut(&Func<'ix>) -> bool,
) -> bool {
   let mut seen = std::collections::HashSet::from([from]);
   let mut front = vec![from];
   for _ in 0..depth {
      let mut next = Vec::new();
      for at in front {
         let Some(func) = ix.function(at).filter(|func| func.size() <= largest) else {
            continue;
         };
         if test(&func) {
            return true;
         }
         next.extend(
            func
               .calls()
               .into_iter()
               .filter(|&callee| seen.insert(callee)),
         );
      }
      front = next;
   }
   false
}

fn float_load(ix: &Index<'_>, step: &Step) -> Option<(Reg, isize)> {
   use crate::index::op::Native;
   match step.native {
      Native::X86(_) => {
         use iced_x86::{
            Decoder,
            DecoderOptions,
            OpKind,
            Register,
         };
         let code = ix.image.read(step.at, usize::from(step.len))?;
         let insn = Decoder::with_ip(64, code, step.at as u64, DecoderOptions::NONE).decode();
         let base = insn.memory_base().full_register();
         if !insn.op0_register().is_xmm()
            || insn.op1_kind() != OpKind::Memory
            || insn.memory_index() != Register::None
            || !base.is_gpr64()
         {
            return None;
         }
         Some((
            Reg::try_from(base.number()).ok()?,
            isize::try_from(insn.memory_displacement64().cast_signed()).ok()?,
         ))
      },
      Native::Arm64(_) => {
         const LDR_D: u32 = 0xFD40_0000;
         const MASK: u32 = 0xFFC0_0000;
         let word = u32::from_le_bytes(ix.image.read(step.at, 4)?.try_into().ok()?);
         if word & MASK != LDR_D {
            return None;
         }
         let base = Reg::try_from((word >> 5) & 0x1F).ok()?;
         Some((base, isize::try_from((word >> 10) & 0xFFF).ok()? * 8))
      },
      Native::Thumb(_) => None,
   }
}

fn choice_number(ix: &Index<'_>, choices: &BuiltinChoices) -> Found<u64> {
   use crate::locate::serde_layout;
   let choice = serde_layout::struct_serializer(ix, b"CommandChoice", &[b"name", b"value"])?;
   let steps = choice.flat_steps();
   let value_at = serde_layout::offset(ix, &steps, b"value")?;
   if value_at != choices.choice_value_at {
      return Err(format!(
         "choices keep their value at {value_at:#x}, not {:#x}",
         choices.choice_value_at
      ));
   }
   let value = serde_layout::field_serializer(ix, &steps, b"value")?;
   let mut found = Vec::new();
   reaches(ix, value, SHIM, 3, |func| {
      if let Some(highest) = niche_variants(ix, func) {
         found.push((func.start, highest));
      }
      false
   });
   match found[..] {
      [] => Err("no choice value serializer".to_owned()),
      [(_, highest), ref rest @ ..] if rest.iter().any(|&(_, other)| other != highest) => {
         Err(format!("choice value serializers disagree: {found:x?}"))
      },
      [(_, 1), ..] => Ok(CHOICE_INTEGER + 1),
      [(func, highest), ..] => {
         Err(format!(
            "choice values in {func:#x} have {} niche variants",
            highest + 1
         ))
      },
   }
}

fn niche_variants(ix: &Index<'_>, func: &Func<'_>) -> Option<u64> {
   const MOST: usize = 0x100;
   if func.size() > MOST {
      return None;
   }
   let steps = func.flat_steps();
   let base = steps.iter().find_map(|step| {
      match step.op {
         Op::Load {
            base,
            offset: 0,
            size: 8,
            ..
         } => Some(base),
         _ => None,
      }
   })?;
   let reads = |at: isize| {
      steps.iter().any(|step| {
         matches!(step.op,
            Op::Load { base: from, offset, size: 8, .. }
            | Op::LoadPair { base: from, offset, size: 8, .. } if from == base && offset == at)
      })
   };
   let float = steps
      .iter()
      .any(|step| float_load(ix, step) == Some((base, 8)));
   let string = reads(0x10)
      || steps
         .iter()
         .any(|step| matches!(step.op, Op::LoadPair { base: from, offset: 8, .. } if from == base));
   if !(float && reads(8) && string) {
      return None;
   }
   steps
      .iter()
      .filter_map(|step| {
         match step.op {
            Op::Cmp { value, .. } if value < 8 => Some(value),
            _ => None,
         }
      })
      .max()
}
