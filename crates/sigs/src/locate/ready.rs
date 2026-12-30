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
   pick::Pick,
};

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct SourceOfReady {
   pub handler: usize,
   pub text:    usize,
}

pub fn source(ix: &CodeMap<'_>, ready: usize) -> Found<SourceOfReady> {
   let parse = first_call(ix, ready)?;
   let (handler, text) = parsed_text(ix, &parse)
      .or_else(|err| size_checked_text(ix, &parse).map_err(|other| format!("{err}; {other}")))?;
   Ok(SourceOfReady { handler, text })
}

pub fn parses_supplement(ix: &CodeMap<'_>, handler: usize) -> Found<usize> {
   let parse = first_call(ix, handler)?.start;
   let elsewhere = fed_with(ix, parse)?
      .iter()
      .any(|&(caller, _)| caller != handler);
   elsewhere.then_some(parse).ok_or_else(|| {
      format!("only its handler at {handler:#x} feeds the parse at {parse:#x} with text")
   })
}

fn first_call<'ix>(ix: &'ix CodeMap<'ix>, handler: usize) -> Found<Func<'ix>> {
   ix.func(handler)?.call(0)
}

fn parsed_text(ix: &CodeMap<'_>, parse: &Func<'_>) -> Found<(usize, usize)> {
   const LEAST_CALLERS: usize = 3;
   let callers = parse.callers();
   if callers.len() < LEAST_CALLERS {
      return Err(format!(
         "{parse:?} has {} callers, too few for READY's parse",
         callers.len()
      ));
   }
   let (ptr, len) = (ix.isa.takes_after_slot(0)?, ix.isa.takes_after_slot(1)?);
   let text = callers
      .filter(|func| keeps_text(func, ptr, len))
      .one("reading the text of READY")?;
   fed_with(ix, text.start)?
      .into_iter()
      .agreed("where the text of READY comes from")
}

fn size_checked_text(ix: &CodeMap<'_>, parse: &Func<'_>) -> Found<(usize, usize)> {
   const LARGEST: [u64; 2] = [0x20_0000, 0x20_0001];
   const REACH: usize = 4;
   let len: Reg = if ix.isa == Isa::Aarch64 { 1 } else { 2 };
   let checks_size =
      |op| matches!(op, Op::Cmp { reg, value } if reg == len && LARGEST.contains(&value));
   let handlers = parse
      .callers()
      .into_iter()
      .flat_map(|feeder| feeder.callers());
   let texts = handlers.flat_map(|handler| {
      let steps = handler.steps();
      let checked = |(at, step): (usize, &crate::index::Step)| {
         let after = steps[at + 1..].iter().take(REACH);
         let text = step.op.callee()?;
         after
            .map(|step| step.op)
            .any(checks_size)
            .then_some((handler.start, text))
      };
      steps
         .iter()
         .enumerate()
         .filter_map(checked)
         .collect::<Vec<_>>()
   });
   texts.agreed("READY text size check")
}

fn fed_with(ix: &CodeMap<'_>, callee: usize) -> Found<Vec<(usize, usize)>> {
   let ptr = ix.isa.takes_after_slot(0)?;
   let source = |site: usize| {
      let caller = ix.function(site)?;
      let mut steps = caller.steps();
      steps.truncate(steps.iter().position(|step| step.at == site)? + 1);
      let before = steps[..steps.len() - 1].iter().rposition(flow::calls)?;
      let source = steps[before].op.callee()?;
      let mut fed = false;
      flow::follow(ix.isa, &steps[before + 1..], ix.isa.ret(), |step, holds| {
         fed = step.at == site && holds(ptr);
      });
      fed.then_some((caller.start, source))
   };
   Ok(ix
      .call_sites(callee)
      .into_iter()
      .filter_map(source)
      .collect())
}

fn keeps_text(func: &Func<'_>, ptr: Reg, len: Reg) -> bool {
   const HEAD: usize = 48;
   let mut unwritten = RegSet::of(ptr);
   unwritten.add(len);
   let mut kept = Vec::new();
   for step in func.head(HEAD) {
      let words = step.op.stores().filter(|(_, place)| place.size == 8);
      kept.extend(words.filter(|&(value, _)| unwritten.holds(value)));
      for reg in [ptr, len] {
         if step.sets(reg) {
            unwritten.remove(reg);
         }
      }
   }
   kept.iter().any(|&(value, place)| {
      value == Value::Reg(ptr) && kept.contains(&(Value::Reg(len), place.next()))
   })
}
