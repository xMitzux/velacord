use crate::{
   Found,
   index::{
      Index,
      RegSet,
      Value,
   },
};

const NO_BUTTON: u64 = u64::MAX;

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct CallButtons {
   pub func:  usize,
   pub video: usize,
}

pub fn call_buttons(ix: &Index<'_>) -> Found<CallButtons> {
   let func = ix
      .literal(b"PrivateChannelCallButton")
      .one("call buttons")?;
   if func.callers().is_empty() {
      return Err(format!("nothing calls {func:?}"));
   }
   let (mut answer, mut empty) = (RegSet::of(ix.isa.sret()), RegSet::default());
   let mut slots = Vec::new();
   for step in &func.steps() {
      if let Some((value, place)) = step.op.store()
         && place.size == 8
         && answer.has(place.base)
         && (value == Value::Imm(NO_BUTTON) || empty.holds(value))
      {
         slots.push(place.offset);
      }
      answer.pass(ix.isa, step);
      empty.lose(ix.isa, step);
      if let Some((reg, NO_BUTTON)) = step.op.constant() {
         empty.add(reg);
      }
   }
   if let [0, video] = slots[..]
      && video > 0
   {
      return Ok(CallButtons {
         func:  func.start,
         video: video.unsigned_abs(),
      });
   }
   Err(format!("{func:?} leaves out buttons at {slots:x?}"))
}
