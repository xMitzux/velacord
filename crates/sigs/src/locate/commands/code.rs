use std::collections::HashSet;

use super::{
   Callee,
   CommandTable,
   arity_at,
   at_most,
   reads_x8,
   table::{
      conversion_for,
      listing,
   },
};
use crate::{
   Found,
   index::{
      Body,
      CodeMap,
      Func,
      Op,
      Place,
      Reg,
      Step,
   },
   pick::Pick,
};

pub const LOOKUP_ARGS: usize = 7;
pub const LOOKUP_EXTRA_ARGS: usize = LOOKUP_ARGS + 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Converter {
   pub call:        Callee,
   pub takes_state: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Matcher {
   pub call:       Callee,
   #[serde(default)]
   pub extra_args: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CommandRecord {
   pub size:  usize,
   pub id_at: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CommandCode {
   pub collect: Callee,
   pub convert: Converter,
   pub matcher: Matcher,
   pub by_id:   Callee,
   pub command: CommandRecord,
}

pub fn command_code(ix: &CodeMap<'_>, table: &CommandTable) -> Found<CommandCode> {
   let listing = listing(ix, table)?;
   let collect = *listing
      .calls()
      .last()
      .ok_or("getBuiltInCommands collects nothing")?;
   let collect = ix.func(collect)?;
   let convert = conversion_for(ix, &collect).ok_or("nothing converts a built-in command")?;
   let convert = ix.func(convert)?;
   let matcher = ix.funcs(ix.uses(table.rows.start));
   let matcher =
      matcher.filter(|func| func.start != listing.start && func.calls().contains(&convert.start));
   let matcher = matcher.one("matching what was typed with the commands Discord brings")?;
   let known = [vec![collect.start, matcher.start], collect.calls()].concat();
   let by_id = ix.funcs(ix.call_sites(convert.start));
   let by_id = by_id
      .filter(|func| !known.contains(&func.start))
      .one("lookup of built-in commands by id")?;

   let command_size = command_size(&matcher.plain_steps())?;
   let extra_args = arity_at(ix, &matcher) == Some(LOOKUP_EXTRA_ARGS);
   let expected = LOOKUP_ARGS + if extra_args { 2 } else { 0 };
   at_most(ix, collect.start, 2, "collector")?;
   at_most(ix, convert.start, 5, "converter")?;
   at_most(ix, matcher.start, expected, "matcher")?;
   at_most(ix, by_id.start, LOOKUP_ARGS, "finding a command by its id")?;
   let matcher = Callee::of(ix, &matcher);
   Ok(CommandCode {
      collect: Callee::of(ix, &collect),
      convert: Converter {
         call:        Callee::of(ix, &convert),
         takes_state: takes_state(ix, &convert, table.field.key_at)?,
      },
      matcher: Matcher {
         call: matcher,
         extra_args,
      },
      by_id:   Callee::of(ix, &by_id),
      command: CommandRecord {
         size:  command_size,
         id_at: id_at(ix, matcher, command_size)?,
      },
   })
}

fn takes_state(ix: &CodeMap<'_>, convert: &Func<'_>, key_at: usize) -> Found<bool> {
   const APART: isize = 1 << 30;
   let first = usize::from(!reads_x8(ix, convert));
   let given = [(ix.isa.takes(first)?, 0), (ix.isa.takes(first + 1)?, APART)];
   let body = Body::given(ix, convert.plain_steps(), &given);
   let loads = body.lines().flat_map(|line| {
      let loads = line.op().loads();
      loads.filter_map(move |(_, from)| line.in_given(from))
   });
   let read = loads.collect::<HashSet<_>>();
   let reads_key = |entry: isize| {
      let key = entry.checked_add_unsigned(key_at);
      let words = key.map(|key| [key, key + WORD]);
      words.is_some_and(|words| words.iter().all(|word| read.contains(word)))
   };
   match [0, APART].map(reads_key) {
      [true, false] => Ok(false),
      [false, true] => Ok(true),
      [_, both] => {
         Err(format!(
            "the converter of built-in commands reads a key from both arguments: {both}"
         ))
      },
   }
}

fn id_at(ix: &CodeMap<'_>, matcher: Callee, command_size: usize) -> Found<usize> {
   let word = WORD;
   let slot = matcher.slot(ix)?;
   let mut ids = Vec::new();
   for caller in ix.funcs(ix.call_sites(matcher.at)).iter() {
      let steps = caller.plain_steps();
      let calls = steps.iter().enumerate();
      for (at, _) in calls.filter(|(_, step)| step.op == Op::Call(matcher.at)) {
         let (before, after) = (&steps[..at], &steps[at + 1..]);
         let out = before.iter().rev().find_map(|step| {
            match step.op {
               Op::Offset { reg, base, disp } if reg == slot => Some((base, disp)),
               _ => None,
            }
         });
         let Some((base, out)) = out else {
            continue;
         };
         let after = after.iter().take_while(|step| step.op.callee().is_none());
         let loads = after.filter_map(|step| step.op.loads().next());
         let fields = loads
            .filter(|(_, from)| from.base == base)
            .map(|(_, from)| from.disp - out);
         let first = fields
            .filter(|&field| field >= word && field.cast_unsigned() < command_size)
            .min();
         ids.extend(first.and_then(|field| usize::try_from(field - word).ok()));
      }
   }
   ids.into_iter().agreed("id of a matched built-in command")
}

const SECTION: isize = 0x18;
const WORD: isize = 8;

fn command_size(steps: &[Step]) -> Found<usize> {
   const WHAT: &str = "size of a matched built-in command";
   let named = steps.iter().filter_map(|step| step.op.constant());
   let named = named.filter_map(|(_, value)| isize::try_from(value).ok());
   let named = named.collect::<HashSet<_>>();
   let stores = steps.iter().filter_map(|step| Some(step.op.store()?.1));
   let stores = stores.collect::<Vec<_>>();
   let flags = stores.iter().filter(|into| {
      let word = |by: isize| stores.contains(&Place::word(into.base, into.disp + by));
      into.size == 1
         && into.disp > SECTION
         && named.contains(&into.disp)
         && named.contains(&(into.disp - SECTION))
         && word(WORD)
         && word(2 * WORD)
   });
   let mut sizes = flags.map(|into| into.disp - SECTION).settled();
   if sizes.is_empty() {
      sizes = inlined_sizes(steps);
   }
   let size = sizes.into_iter().single(WHAT)?;
   usize::try_from(size).map_err(|err| format!("{WHAT}: {err}"))
}

fn inlined_sizes(steps: &[Step]) -> Vec<isize> {
   let stores = |base: Reg, disp: isize| {
      steps.iter().any(|step| {
         let word = step.op.store().map(|(_, into)| into);
         let lanes = step.op.lanes().filter(|lane| lane.writes);
         let mut lanes = lanes.map(|lane| (lane.place, step.op.vectors()));
         word.is_some_and(|into| (into.base, into.disp) == (base, disp))
            || lanes.any(|(into, vectors)| {
               let is_pair = matches!(vectors, Some((_, 2, _)));
               let end = into.disp + if is_pair { isize::from(into.size) } else { 1 };
               into.base == base && (into.disp..end).contains(&disp)
            })
      })
   };
   let flags = steps.iter().enumerate().filter_map(|(at, step)| {
      let (_, flag) = step.op.store().filter(|(_, into)| into.size == 1)?;
      let words = Place::word(flag.base, flag.disp + WORD);
      let mut after = steps[at + 1..].iter();
      let has_pair = after.any(|step| {
         matches!(step.op, Op::StorePair { base, disp, size: 8, .. }
            if Place::word(base, disp) == words)
      });
      let size = flag.disp - SECTION;
      let filled = size > 0 && stores(flag.base, size) && stores(flag.base, flag.disp - WORD);
      (has_pair && filled).then_some(size)
   });
   flags.settled()
}

pub fn submit(ix: &CodeMap<'_>) -> Found<Callee> {
   const WHAT: &str = "composer submit";
   let compose = ix.source("expressions/src/compose.rs");
   let submit = ix.source("client/src/ops/submit.rs").filter(|func| {
      let mut callees = func.calls().into_iter();
      callees.any(|callee| compose.starts_with(callee))
   });
   let submit = submit.one(WHAT)?;
   at_most(ix, submit.start, 6, WHAT)?;
   Ok(Callee::of(ix, &submit))
}
