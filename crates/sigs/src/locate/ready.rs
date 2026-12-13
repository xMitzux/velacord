use crate::{
   Found,
   index::{
      Func,
      Index,
      Op,
      Reg,
      Value,
      flow,
   },
};

const HEAD: usize = 48;

pub fn ready_parse<'ix>(ix: &'ix Index<'ix>, ready: usize) -> Found<Func<'ix>> {
   let first = *ix
      .func(ready)?
      .calls()
      .first()
      .ok_or_else(|| format!("READY handler at {ready:#x} makes no call"))?;
   let parse = ix.func(first)?;
   let callers = parse.callers().len();
   if callers < 3 {
      return Err(format!(
         "READY's first call at {first:#x} has {callers} callers, too few for its parse"
      ));
   }
   Ok(parse)
}

pub fn ready_text(ix: &Index<'_>, parse: &Func<'_>) -> Found<usize> {
   let ptr = ix.isa.slot_arg(0).ok_or("no text argument register")?;
   let len = ix.isa.slot_arg(1).ok_or("no length argument register")?;
   parse
      .callers()
      .filter(|func| stores_text(func, ptr, len))
      .one("READY text parse")
      .map(|func| func.start)
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct ReadySource {
   pub handler: usize,
   pub text:    usize,
}

pub fn ready_source(ix: &Index<'_>, text: usize) -> Found<ReadySource> {
   let found = fed_sites(ix, text)?;
   let (handler, text) = crate::only(found, "READY text source")?;
   Ok(ReadySource { handler, text })
}

pub fn supplemental_parse(ix: &Index<'_>, handler: usize) -> Found<usize> {
   let parse = *ix
      .func(handler)?
      .calls()
      .first()
      .ok_or_else(|| format!("READY_SUPPLEMENTAL handler at {handler:#x} makes no call"))?;
   let inline = fed_sites(ix, parse)?
      .into_iter()
      .filter(|&(caller, _)| caller != handler)
      .count();
   if inline == 0 {
      return Err(format!(
         "READY_SUPPLEMENTAL's first call at {parse:#x} is not fed frame text outside its handler"
      ));
   }
   Ok(parse)
}

fn fed_sites(ix: &Index<'_>, callee: usize) -> Found<Vec<(usize, usize)>> {
   let ptr = ix.isa.slot_arg(0).ok_or("no text argument register")?;
   let ret = ix.isa.ret();
   let mut found = Vec::new();
   for site in ix.call_sites(callee) {
      let Some(caller) = ix.function(site) else {
         continue;
      };
      let steps = caller.steps();
      let Some(at) = steps.iter().position(|step| step.at == site) else {
         continue;
      };
      let Some(call) = steps[..at].iter().rposition(flow::calls) else {
         continue;
      };
      let Op::Call(source) = steps[call].op else {
         continue;
      };
      let mut fed = false;
      flow::follow(ix.isa, &steps[call + 1..=at], ret, |step, holds| {
         if step.at == site {
            fed = holds(ptr);
         }
      });
      if fed {
         found.push((caller.start, source));
      }
   }
   Ok(found)
}

fn stores_text(func: &Func<'_>, ptr: Reg, len: Reg) -> bool {
   let mut live = 1_u32 << ptr | 1 << len;
   let mut stored = Vec::<(Reg, Reg, isize)>::new();
   for step in func.head(HEAD) {
      let mut store = |value: Reg, base: Reg, offset: isize| {
         if live & 1 << value != 0 {
            stored.push((value, base, offset));
         }
      };
      match step.op {
         Op::Store {
            value: Value::Reg(value),
            base,
            offset,
            size: 8,
         } => store(value, base, offset),
         Op::StorePair {
            values: [first, second],
            base,
            offset,
            size: 8,
         } => {
            store(first, base, offset);
            store(second, base, offset + 8);
         },
         _ => {},
      }
      live &= !step.writes;
   }
   stored
      .iter()
      .any(|&(value, base, offset)| value == ptr && stored.contains(&(len, base, offset + 8)))
}
