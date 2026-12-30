use std::collections::{
   BTreeSet,
   HashMap,
};

use super::{
   Callee,
   CommandCode,
   at_most,
   stored::{
      Constant,
      constants,
      ever_copies,
   },
};
use crate::{
   Found,
   index::{
      Body,
      CodeMap,
      Func,
      Isa,
      Line,
      Op,
      Reg,
   },
   locate::arguments_on_stack,
   pick::Pick,
};

pub const TAG_FOR_OK: u64 = u64::MAX - 1;

const PICKERS: u64 = 10;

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
pub struct ResultShape {
   pub size:       usize,
   pub tag_for_ok: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CommandRunner {
   pub execute: Callee,
   pub runner:  Callee,
   pub clear:   Clear,
   pub result:  ResultShape,
}

pub fn command_runner(ix: &CodeMap<'_>, code: &CommandCode) -> Found<CommandRunner> {
   const JUMP: usize = 4;
   const ARGS: Option<usize> = Some(7);
   let executor = executor(ix, code)?;
   if ix.isa != Isa::Aarch64 && arguments_on_stack(ix, &executor) != ARGS {
      return Err(format!("{executor:?} takes other arguments than before"));
   }
   let resolver = executor
      .callers()
      .one("finding out which command was meant")?;
   let execute = Callee::of(ix, &executor);
   let result = ShapeOfResult::of(ix, &executor, execute.slot(ix)?)?;
   let action_at = action_at(ix, &resolver)?;
   if action_at != if result.wrapped { 8 } else { 0 } {
      return Err(format!(
         "{resolver:?} keeps its action at {action_at:#x}, with a wrapped result: {}",
         result.wrapped
      ));
   }
   let users = ix.funcs(ix.call_sites(resolver.start));
   let jumps = users.filter(|func| func.start != resolver.start && func.size() <= JUMP);
   let entries = [vec![resolver.start], jumps.starts()].concat();
   let runners = entries.iter().flat_map(|&entry| {
      let callers = ix.funcs(ix.call_sites(entry)).into_iter();
      callers.filter_map(move |caller| {
         let clear = clears_draft(ix, &caller.flat_body(), &[entry, resolver.start])?;
         Some((Callee::of(ix, &caller), clear))
      })
   });
   let (runner, clear) = runners.single("running what Discord brings")?;
   at_most(ix, runner.at, 6, "runner")?;
   if let Clear::Direct(clear) = clear {
      at_most(ix, clear, 3, "draft clearing")?;
   }
   Ok(CommandRunner {
      execute,
      runner,
      clear,
      result: ResultShape {
         size:       result.size,
         tag_for_ok: result.wrapped.then_some(TAG_FOR_OK),
      },
   })
}

fn executor<'ix>(ix: &'ix CodeMap<'_>, code: &CommandCode) -> Found<Func<'ix>> {
   const SMALLEST: usize = 1500;
   let callees = |at: usize| ix.function(at).map_or_else(Vec::new, |func| func.calls());
   let matches = |at: usize| callees(at).contains(&code.matcher.call.at);
   let looks_up = |resolver: &Func<'_>| {
      let mut direct = resolver.calls().into_iter();
      direct.any(|callee| {
         matches(callee) || code.matcher.extra_args && callees(callee).into_iter().any(matches)
      })
   };
   let named = ix.literal(b"delete_messages").and(&ix.literal(b"new_nick"));
   let executors = named.filter(|func| {
      let resolvers = func.callers();
      func.size() >= SMALLEST && resolvers.len() == 1 && resolvers.iter().all(looks_up)
   });
   executors.one("what a command does in the end")
}

fn clears_draft(ix: &CodeMap<'_>, body: &Body, resolver: &[usize]) -> Option<Clear> {
   const LEAVE: u64 = 1;
   const SCHEDULE: u64 = 9;
   const NEAR: usize = 6;
   let compares =
      |line: &Line<'_>, wanted: u64| matches!(line.op(), Op::Cmp { value, .. } if value == wanted);
   let mut calls = body.calls();
   let (call, _) = calls.find(|(_, callee)| resolver.contains(callee))?;
   let mut behind = body.after(call.at);
   let pickers = behind.find(|line| compares(line, PICKERS))?.at;
   let leaves = body.lines().skip(pickers).filter(|line| {
      let mut next = body.after(line.at).take(NEAR);
      compares(line, LEAVE) && next.any(|line| compares(&line, SCHEDULE))
   });
   let cleared = leaves.filter_map(|leave| {
      let from = leave.at.saturating_sub(NEAR).max(pickers);
      let before = body.lines().take(leave.at).skip(from);
      let mut callees = before.filter_map(|line| line.op().callee());
      let direct = callees.find(|&callee| !is_dispatch(ix, callee));
      direct
         .map(Clear::Direct)
         .or_else(|| clear_handler(ix, body, pickers, leave.at))
   });
   let mut cleared = cleared.collect::<Vec<_>>();
   cleared.dedup();
   cleared.into_iter().lone()
}

fn is_dispatch(ix: &CodeMap<'_>, func: usize) -> bool {
   const JUMP: usize = 4;
   let func = ix.function(func);
   func.is_none_or(|func| func.size() <= JUMP && func.calls().is_empty())
}

fn clear_handler(ix: &CodeMap<'_>, body: &Body, pickers: usize, leave: usize) -> Option<Clear> {
   const REACH: usize = 20;
   const LARGEST: isize = 0x80;
   let from = leave.saturating_sub(REACH).max(pickers);
   let mut before = body.lines().take(leave).skip(from).rev();
   let (line, get) = before.find_map(|line| {
      let get = line.op().callee().filter(|&get| !is_dispatch(ix, get))?;
      Some((line, get))
   })?;
   let get = Callee::of(ix, &ix.func(get).ok()?);
   let out = line.reg(get.slot(ix).ok()?).stack()?;
   let (mut set_at, mut call_at) = (None, None);
   for at in line.at + 1..leave {
      let line = body.line(at)?;
      let op = line.op();
      let tested = op.compares().filter(|&(_, value)| value == 0);
      let read = op.load().map(|(_, from)| from);
      let read = read.or_else(|| ix.changed(line.step).filter(|_| op == Op::Other));
      let place = tested.map(|(place, _)| place).or(read);
      let place = place.filter(|place| place.size == 8);
      let field = place.and_then(|place| usize::try_from(line.on_stack(place)? - out).ok());
      let Some(field) = field.filter(|&field| field < LARGEST.cast_unsigned()) else {
         continue;
      };
      let branches = body.line(at + 1)?.op().is_branch();
      if tested.is_some() {
         set_at = set_at.or(Some(field));
      } else if set_at.is_some() {
         call_at = call_at.or(Some(field));
      } else if branches {
         set_at = Some(field);
      }
   }
   Some(Clear::Handler {
      get,
      set_at: set_at?,
      call_at: call_at?,
   })
}

struct ShapeOfResult {
   size:    usize,
   wrapped: bool,
}

impl ShapeOfResult {
   fn of(ix: &CodeMap<'_>, executor: &Func<'_>, slot: Reg) -> Found<Self> {
      const ERROR_TAG: u64 = u64::MAX;
      const FEWEST: usize = 5;
      let steps = executor.plain_steps();
      let outs = ever_copies(&steps, slot);
      let stored = constants(ix, &steps);
      let tags = |wanted: u64| {
         stored.iter().any(|stored| {
            stored.value == wanted && stored.place.disp == 0 && outs.has(stored.place.base)
         })
      };
      let (fails, wrapped) = (tags(ERROR_TAG), tags(TAG_FOR_OK));
      let mut longest = 0;
      let mut filled = HashMap::<Reg, BTreeSet<isize>>::new();
      for step in &steps {
         if matches!(step.op, Op::Call(_) | Op::Jump(_) | Op::Fork(_) | Op::Ret) {
            filled.clear();
         }
         for (_, into) in step.op.stores() {
            if into.size != 8 || !outs.has(into.base) {
               continue;
            }
            let words = filled.entry(into.base).or_default();
            words.insert(into.disp);
            let run = (0..).step_by(8).zip(words.range(0..));
            longest = longest.max(run.take_while(|(at, word)| at == *word).count());
         }
      }
      if !fails || longest < FEWEST + usize::from(wrapped) {
         return Err(format!(
            "{executor:?} returns {longest} words, with an error: {fails}, wrapped: {wrapped}"
         ));
      }
      Ok(Self {
         size: longest * 8,
         wrapped,
      })
   }
}

fn action_at(ix: &CodeMap<'_>, resolver: &Func<'_>) -> Found<isize> {
   const NEAR: usize = 3;
   const ACTIONS: std::ops::RangeInclusive<u64> = PICKERS..=PICKERS + 1;
   let slot = Callee::of(ix, resolver).slot(ix)?;
   let steps = resolver.plain_steps();
   let outs = ever_copies(&steps, slot);
   let mut stored = constants(ix, &steps);
   stored.retain(|stored| outs.has(stored.place.base));
   let is_wrapped = |action: &Constant| {
      stored.iter().any(|tag| {
         tag.place.disp == 0 && tag.value == TAG_FOR_OK && tag.at.abs_diff(action.at) <= NEAR
      })
   };
   let actions = stored
      .iter()
      .filter(|action| ACTIONS.contains(&action.value));
   let actions = actions
      .filter(|action| action.place.disp == 0 || action.place.disp == 8 && is_wrapped(action));
   actions
      .map(|action| action.place.disp)
      .agreed("place of the resolver's action")
}
