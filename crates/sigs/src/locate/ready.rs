use crate::{
   Found,
   index::{
      Func,
      Index,
      Isa,
      Op,
      Reg,
      Value,
      flow,
   },
};

const HEAD: usize = 48;
const TEXT_CAPS: [u64; 2] = [0x20_0000, 0x20_0001];
const CAP_REACH: usize = 4;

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

pub fn source(ix: &Index<'_>, ready: usize) -> Found<ReadySource> {
   ready_parse(ix, ready)
      .and_then(|parse| ready_source(ix, ready_text(ix, &parse)?))
      .or_else(|err| capped_source(ix, ready).map_err(|other| format!("{err}; {other}")))
}

fn capped_source(ix: &Index<'_>, ready: usize) -> Found<ReadySource> {
   let length = match ix.isa {
      Isa::Aarch64 | Isa::Thumb2 => 1,
      #[cfg(desktop_locators)]
      Isa::X86_64 { .. } => 2,
   };
   let first = *ix
      .func(ready)?
      .calls()
      .first()
      .ok_or_else(|| format!("READY handler at {ready:#x} makes no call"))?;
   let mut found = Vec::new();
   for feeder in ix.func(first)?.callers() {
      for handler in feeder.callers() {
         let steps = handler.steps();
         for (at, step) in steps.iter().enumerate() {
            let Op::Call(text) = step.op else {
               continue;
            };
            let capped = steps[at + 1..]
               .iter()
               .take(CAP_REACH)
               .any(|next| matches!(next.op, Op::Cmp { reg, value } if reg == length && TEXT_CAPS.contains(&value)));
            if capped {
               found.push((handler.start, text));
            }
         }
      }
   }
   let (handler, text) = crate::only(found, "READY text size check")?;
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
