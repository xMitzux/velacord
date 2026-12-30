use std::collections::{
   HashMap,
   HashSet,
};

use crate::{
   Found,
   index::{
      CodeMap,
      Func,
      Isa,
      Op,
      Reg,
      RegSet,
      Value,
      flow,
   },
   locate::argument_on_stack,
   pick::Pick,
};

mod choices;
mod code;
mod lookup;
mod run;
mod sections;
mod stored;
mod table;

pub use self::{
   choices::{
      Bound,
      ChoiceRecord,
      CommandChoices,
      ListLayout,
      OptionRecord,
      OptionShape,
      Span,
      WHOLE_CHOICE,
      command_choices,
      command_option_layout,
   },
   code::{
      CommandCode,
      CommandRecord,
      Converter,
      LOOKUP_ARGS,
      LOOKUP_EXTRA_ARGS,
      Matcher,
      command_code,
      submit,
   },
   lookup::{
      CommandLookup,
      command_analytics,
      command_lookup,
   },
   run::{
      Clear,
      CommandRunner,
      ResultShape,
      TAG_FOR_OK,
      command_runner,
   },
   sections::{
      CommandSections,
      SectionRecord,
      SectionTags,
      command_sections,
   },
   table::{
      CommandTable,
      EntryFields,
      Rows,
      command_table,
      entry,
      option,
   },
};

const POLL: usize = 0x18;
const PENDING: &str = "get_pending_reply";
const SESSION: &str = "list_guilds";

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Commands {
   pub runner:      usize,
   pub pending_get: Option<usize>,
}

pub fn commands(ix: &CodeMap<'_>) -> Found<Commands> {
   const WIDEST: usize = 64;
   let polls = ix.source("client/src/command.rs").starts();
   let slots = polls
      .into_iter()
      .flat_map(|poll| ix.image.words_leading_to(poll));
   let futures = slots
      .filter_map(|slot| slot.checked_sub(POLL))
      .filter(|&at| ix.vtable(at).is_some_and(|future| future.align <= WIDEST));
   let boxers = ix.funcs(futures.flat_map(|at| ix.uses(at)));
   let runners = boxers.filter(|func| !ix.funcs(ix.uses(func.start)).is_empty());
   let settings: [&[u8]; 2] = [b"get_settings", b"set_setting"];
   if runners.is_empty() && settings.iter().all(|name| ix.text(name).is_empty()) {
      return Err("this build has no JSON command dispatcher".to_owned());
   }
   let named = rows_naming(ix, PENDING).into_iter();
   let getters = named.filter_map(|row| store_call(ix, &entry_of(ix, row)?));
   Ok(Commands {
      runner:      runners.one("command runner")?.start,
      pending_get: getters.settled().into_iter().lone(),
   })
}

fn name_at<'a>(ix: &CodeMap<'a>, row: usize) -> Option<&'a str> {
   const LONGEST: usize = 128;
   let len = ix.image.one_word_from(row + 8)?;
   if !(1..=LONGEST).contains(&len) {
      return None;
   }
   let name = str::from_utf8(ix.image.read(ix.image.one_word_from(row)?, len)?).ok()?;
   let is_plain = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_';
   name.bytes().all(is_plain).then_some(name)
}

fn entry_of<'ix>(ix: &'ix CodeMap<'_>, row: usize) -> Option<Func<'ix>> {
   let entry = ix.image.one_word_from(row + 16)?;
   ix.function(entry).filter(|func| func.start == entry)
}

fn rows_naming(ix: &CodeMap<'_>, name: &str) -> Vec<usize> {
   let texts = ix.text(name.as_bytes()).into_iter();
   let rows = texts.flat_map(|text| ix.image.words_leading_to(text));
   rows.filter(|&row| name_at(ix, row) == Some(name)).collect()
}

pub fn names<'a>(ix: &CodeMap<'a>) -> Found<Vec<&'a str>> {
   const VARIANT: usize = 16;
   let data = ix
      .image
      .segments
      .iter()
      .filter(|segment| !segment.holds_code);
   let words = data.flat_map(|segment| {
      let end = segment.addr + segment.bytes.len();
      (segment.addr.next_multiple_of(8)..end).step_by(8)
   });
   let rows = words.filter_map(|row| name_at(ix, row).filter(|_| entry_of(ix, row).is_some()));
   let variants = rows_naming(ix, SESSION).into_iter().flat_map(|row| {
      let before = std::iter::successors(Some(row), |row| row.checked_sub(VARIANT));
      let after = std::iter::successors(Some(row), |row| row.checked_add(VARIANT));
      let before = before.map_while(|row| name_at(ix, row));
      before.chain(after.map_while(|row| name_at(ix, row)))
   });
   let names = rows.chain(variants).settled();
   if let Some(missing) = [SESSION, PENDING].iter().find(|name| !names.contains(name)) {
      return Err(format!("no command named {missing}"));
   }
   Ok(names)
}

fn store_call(ix: &CodeMap<'_>, entry: &Func<'_>) -> Option<usize> {
   const RCX: Reg = 1;
   let steps = entry.plain_steps();
   let len = match ix.isa {
      Isa::X86_64 { .. } => RCX,
      isa => isa.arg(2)?,
   };
   let mut numbers = steps.iter().filter_map(|step| step.op.constant());
   let (_, args) = numbers.find(|&(reg, _)| reg == len)?;
   let args = isize::try_from(args).ok()?;
   let behind_args = |base: Reg, disp: isize| {
      disp == args
         || steps.iter().any(|step| {
            matches!(step.op, Op::Offset { base: from, disp: start, .. }
               if from == base && start + args == disp)
         })
   };
   let mut stores = steps.iter().filter_map(|step| step.op.store());
   if !stores.any(|(_, into)| into.size == 8 && behind_args(into.base, into.disp)) {
      return None;
   }
   let mut addresses = steps.iter().rev().filter_map(|step| step.op.address());
   let (_, future) = addresses.next()?;
   let poll = ix.function(ix.image.one_word_from(future + POLL)?)?;
   client_call(ix, &poll, args)
}

fn client_call(ix: &CodeMap<'_>, poll: &Func<'_>, client: isize) -> Option<usize> {
   let args = [ix.isa.arg(0)?, ix.isa.slot_arg(0)?];
   let mut holds = RegSet::default();
   let mut arriving = HashMap::<usize, RegSet>::new();
   for step in &poll.plain_steps() {
      if let Some(joined) = arriving.get(&step.at) {
         holds.join(*joined);
      }
      match step.op {
         Op::Call(callee) if args.iter().any(|&arg| holds.has(arg)) => return Some(callee),
         Op::Fork(target) => arriving.entry(target).or_default().join(holds),
         _ => {},
      }
      holds.pass(ix.isa, step);
      if let Some((reg, from)) = step.op.loads_word()
         && from.disp == client
      {
         holds.add(reg);
      }
   }
   None
}

pub fn make_client(ix: &CodeMap<'_>) -> Found<usize> {
   const WHAT: &str = "Client::new";
   let mut found = ix.spelled(b"Client::new must run on a tokio runtime");
   if found.is_empty() {
      let panics = ix.spelled(b" must run on a tokio runtime");
      let panics = |func: &Func<'_>| {
         func
            .calls()
            .iter()
            .any(|&callee| panics.starts_with(callee))
      };
      found = ix.literal(WHAT.as_bytes()).filter(panics);
   }
   found.one(WHAT).map(|func| func.start)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Callee {
   pub at:     usize,
   pub out_x8: bool,
}

impl Callee {
   fn of(ix: &CodeMap<'_>, func: &Func<'_>) -> Self {
      Self {
         at:     func.start,
         out_x8: reads_x8(ix, func),
      }
   }

   fn slot(self, ix: &CodeMap<'_>) -> Found<Reg> {
      if self.out_x8 {
         ix.isa.returns_through()
      } else {
         ix.isa.takes(0)
      }
   }
}

fn reads_x8(ix: &CodeMap<'_>, func: &Func<'_>) -> bool {
   const X8: Reg = 8;
   let steps = func.plain_steps();
   let mut uses = steps.iter().filter_map(|step| {
      let mut values = step.op.stores().map(|(value, _)| value);
      let reads = step.op.base() == Some(X8)
         || matches!(step.op, Op::Move { src: X8, .. })
         || values.any(|value| value == Value::Reg(X8));
      (reads || step.sets(X8)).then_some(reads)
   });
   ix.isa == Isa::Aarch64 && uses.next() == Some(true)
}

fn arity_at(ix: &CodeMap<'_>, func: &Func<'_>) -> Option<usize> {
   let body = func.flat_body();
   let mut targets = HashSet::new();
   let mut reachable = true;
   let mut last = None;
   for line in body.lines() {
      reachable |= targets.contains(&line.step.at);
      if !reachable {
         continue;
      }
      let op = line.op();
      if let Op::Fork(target) | Op::Jump(target) = op {
         targets.insert(target);
      }
      last = last.max(
         op.load()
            .and_then(|(_, from)| argument_on_stack(ix, line.on_stack(from)?)),
      );
      reachable = !matches!(op, Op::Ret | Op::Jump(_)) && !flow::jumps_away(line.step);
   }
   last.map(|arg| arg + 1)
}

fn at_most(ix: &CodeMap<'_>, func: usize, most: usize, what: &str) -> Found<()> {
   let func = ix.func(func)?;
   if let Some(arity) = arity_at(ix, &func).filter(|&arity| arity > most) {
      return Err(format!(
         "{func:?}, the {what} of built-in commands, has {arity} arguments instead of {most}"
      ));
   }
   Ok(())
}
