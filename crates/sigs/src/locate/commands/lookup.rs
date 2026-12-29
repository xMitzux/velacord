use std::collections::HashSet;

use phoenix_hook::image::WORD;

use super::{
   Callee,
   CommandRunner,
   CommandTable,
   at_most,
};
use crate::{
   Found,
   index::{
      CodeMap,
      Func,
      op,
   },
   pick::Pick,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CommandLookup {
   pub name:      usize,
   pub analytics: usize,
}

pub fn command_lookup(
   ix: &CodeMap<'_>,
   table: &CommandTable,
   run: &CommandRunner,
   submit: Callee,
) -> Found<CommandLookup> {
   const FEWEST_ENTRIES: usize = 3;
   const LARGEST: usize = 2048;
   const LARGEST_GETTER: usize = 32;
   let size = table.rows.bytes();
   let is_entry = |at: usize| {
      let starts = std::iter::once(table.rows.start).chain(table.copies.iter().copied());
      let mut inside = starts.filter_map(|start| at.checked_sub(start));
      inside.any(|disp| disp < size && disp.is_multiple_of(table.rows.stride))
   };
   let gets = |callee: usize| {
      let getter = ix.function(callee);
      getter.is_some_and(|getter| getter.size() <= LARGEST_GETTER && getter.calls().is_empty())
   };
   let names = |func: &Func<'_>| {
      let entries = func.loads().into_iter().filter(|&at| is_entry(at));
      func.size() <= LARGEST
         && func.calls().into_iter().all(gets)
         && entries.settled().len() >= FEWEST_ENTRIES
   };
   let resolver = ix.func(run.execute.at)?.callers();
   let resolver = resolver.one("resolver of built-in commands")?;
   let name = ix.funcs(resolver.calls()).filter(names);
   let name = name.one("lookup of a built-in command's name")?;
   at_most(ix, name.start, 1, "name lookup")?;

   let composes = ix.func(submit.at)?.calls();
   let both = name.callers().and(&resolver.callers());
   let analytics = both
      .filter(|func| !composes.contains(&func.start))
      .one("analytics of built-in commands")?;
   at_most(ix, analytics.start, 5, "analytics")?;
   Ok(CommandLookup {
      name:      name.start,
      analytics: analytics.start,
   })
}

pub fn command_analytics(ix: &CodeMap<'_>, lookup: &CommandLookup) -> Found<Callee> {
   const LARGEST: usize = 0x1000;
   const DEPTH: usize = 3;
   const METHODS: std::ops::Range<usize> = 3..7;
   const NAMER: usize = 32;
   let place = ix.text(b"slash_ui").into_iter().collect::<HashSet<_>>();
   let event = ix.text(b"application_command_used").into_iter();
   let event = event.collect::<HashSet<_>>();

   let steps = ix.func(lookup.analytics)?.flat_steps();
   let passes = steps.iter().enumerate().filter(|(_, step)| {
      let address = step.op.address();
      address.is_some_and(|(_, target)| place.contains(&target))
   });
   let trackers = passes.filter_map(|(at, _)| steps[at..].iter().find_map(|step| step.op.callee()));
   let tracker = trackers.agreed("tracker of used built-in commands")?;

   let names_event = |method: usize| {
      let head = op::decode_head(ix.image, ix.isa, method, method + NAMER, 4);
      let mut addresses = head.iter().filter_map(|step| step.op.address());
      addresses.any(|(_, target)| event.contains(&target))
   };
   let is_event = |at: usize| {
      let mut methods = METHODS.filter_map(|slot| ix.code_at(at + slot * WORD));
      event.contains(&at) || methods.any(names_event)
   };
   let reached = ix.reached(tracker, LARGEST, DEPTH);
   if !reached
      .iter()
      .any(|func| func.loads().into_iter().any(is_event))
   {
      return Err(format!(
         "{tracker:#x} never reports a used application command"
      ));
   }
   at_most(ix, tracker, 6, "analytics tracker")?;
   Ok(Callee::of(ix, &ix.func(tracker)?))
}
