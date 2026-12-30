use crate::{
   Found,
   index::{
      CodeMap,
      Func,
      Isa,
      Op,
   },
   locate::rows::hookable,
   pick::Pick,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct FadeTimes {
   pub arrival:  usize,
   pub deletion: usize,
}

pub fn fade_times(ix: &CodeMap<'_>) -> Found<FadeTimes> {
   if ix.isa == Isa::Aarch64 {
      return Err("this isn't looked up on arm64 so far".to_owned());
   }
   let render = |source: &str, what: &str, keep: &dyn Fn(&Func<'_>) -> bool| {
      ix.source(source).filter(keep).one(what)
   };
   let arriving = render(
      "features_ui/message_arrival.rs",
      "render of an arriving message",
      &|_| true,
   )?;
   let flags = arriving.calls().into_iter();
   let flags = flags.filter(|&callee| asks_for_a_flag(ix, callee));
   let no_motion = flags.agreed("reduced motion check")?;
   let leaving = render(
      "chat/row_motion.rs",
      "render of a deleted message",
      &|func| func.calls().contains(&no_motion),
   )?;
   let [arrival, deletion] = [arriving, leaving].map(|render| tested_call(ix, &render, no_motion));
   Ok(FadeTimes {
      arrival:  arrival?,
      deletion: deletion?,
   })
}

fn tested_call(ix: &CodeMap<'_>, func: &Func<'_>, callee: usize) -> Found<usize> {
   const TEST: usize = 4;
   let steps = func.steps();
   let calls = steps
      .iter()
      .enumerate()
      .filter(|(_, step)| step.op == Op::Call(callee) && hookable(ix, step));
   calls
      .filter(|(at, _)| {
         steps[at + 1..]
            .iter()
            .take(TEST)
            .any(|step| step.op.is_branch())
      })
      .map(|(_, step)| step.at)
      .agreed(&format!("tested call from {func:?} to {callee:#x}"))
}

fn asks_for_a_flag(ix: &CodeMap<'_>, callee: usize) -> bool {
   const LARGEST: usize = 0x30;
   let Some(func) = ix.func(callee).ok().filter(|func| func.size() <= LARGEST) else {
      return false;
   };
   let steps = func.steps();
   let tests_memory = |op| matches!(op, Op::CmpMem { .. } | Op::TestMem { .. });
   let calls = steps
      .iter()
      .filter(|step| step.op.callee().is_some())
      .count();
   if calls != 1 || steps.iter().any(|step| tests_memory(step.op)) {
      return false;
   }
   let ret = ix.isa.ret();
   steps
      .iter()
      .skip_while(|step| step.op.callee().is_none())
      .filter_map(|step| step.op.load())
      .any(|(reg, place)| reg == ret && place.base == ret && place.size == 1)
}
