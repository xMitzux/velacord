use crate::{
   Found,
   index::{
      Func,
      Index,
      Isa,
      Op,
   },
};

const MOST: usize = 0x30;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MessageFade {
   pub arrival:  usize,
   pub deletion: usize,
}

pub fn message_fade(ix: &Index<'_>) -> Found<MessageFade> {
   if ix.isa == Isa::Aarch64 {
      return Err("arm64 not supported yet".to_owned());
   }
   let arrival = ix
      .source("features_ui/message_arrival.rs")
      .one("MessageArrival::render")?;
   let instant = crate::only(
      arrival
         .calls()
         .into_iter()
         .filter(|&target| is_instant_check(ix, target))
         .collect(),
      "message arrival's instant motion check",
   )?;
   let deletion = ix
      .source("chat/row_motion.rs")
      .filter(|func| func.calls().contains(&instant))
      .one("deleted message row render")?;
   Ok(MessageFade {
      arrival:  call_site(ix, &arrival, instant, "message arrival")?,
      deletion: call_site(ix, &deletion, instant, "deleted message row")?,
   })
}

fn call_site(ix: &Index<'_>, func: &Func<'_>, target: usize, what: &str) -> Found<usize> {
   let steps = func.steps();
   let sites = steps
      .iter()
      .enumerate()
      .filter_map(|(at, step)| {
         (step.op == Op::Call(target)
            && super::rows::hookable(ix, step)
            && steps[at + 1..]
               .iter()
               .take(4)
               .any(|next| matches!(next.op, Op::Branch(_))))
         .then_some(step.at)
      })
      .collect();
   crate::only(sites, &format!("{what} instant motion call"))
}

fn is_instant_check(ix: &Index<'_>, start: usize) -> bool {
   let Some(func) = ix.function(start) else {
      return false;
   };
   if func.start != start || func.size() > MOST {
      return false;
   }
   let steps = func.steps();
   let mut call = None;
   for (at, step) in steps.iter().enumerate() {
      match step.op {
         Op::Call(_) if call.is_none() => call = Some(at),
         Op::CmpMem { .. } | Op::TestMem { .. } | Op::Call(_) => return false,
         _ => {},
      }
   }
   let Some(call) = call else {
      return false;
   };
   let ret = ix.isa.ret();
   steps[call + 1..].iter().any(|step| {
      matches!(
         step.op,
         Op::Load { reg, base, size: 1, .. } if reg == ret && base == ret
      )
   })
}
