use crate::{
   Found,
   index::{
      CodeMap,
      Op,
      Value,
   },
   one,
};

const TASK: &[u8] = b"video background: preview not handed over; applying it live";
const TASK_TOO: &[u8] = b"video background: not applied";
const WIDE: u64 = 0x500;
const TALL: u64 = 0x2D0;
const NEAR_STEPS: usize = 12;

pub fn picture_decoder(ix: &CodeMap<'_>) -> Found<usize> {
   let task = ix
      .literal(TASK)
      .and(&ix.literal(TASK_TOO))
      .one("camera background task")?;
   let wide_arg = ix
      .isa
      .arg(3)
      .ok_or("the fourth argument isn't in a register")?;
   let steps = task.steps();
   let mut found = steps
      .iter()
      .enumerate()
      .filter_map(|(at, step)| {
         let Op::Call(target) = step.op else {
            return None;
         };
         let before = &steps[at.saturating_sub(NEAR_STEPS)..at];
         let since = before
            .iter()
            .rposition(|step| matches!(step.op, Op::Call(_)))
            .map_or(before, |last| &before[last + 1..]);
         let wide = since.iter().any(
            |step| matches!(step.op, Op::Imm { reg, value } if reg == wide_arg && value == WIDE),
         );
         (wide && since.iter().any(|step| holds(step.op, TALL))).then_some(target)
      })
      .collect::<Vec<_>>();
   crate::distinct(&mut found);
   let decoder = one("camera background decoder", &found)?;
   match ix.call_sites(decoder).len() {
      1 => Ok(decoder),
      sites => Err(format!("camera background decoder has {sites} callers")),
   }
}

fn holds(op: Op, wanted: u64) -> bool {
   match op {
      Op::Imm { value, .. } => value == wanted,
      Op::Store {
         value: Value::Imm(value),
         ..
      } => value == wanted,
      _ => false,
   }
}
