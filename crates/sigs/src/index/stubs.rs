use super::{
   CodeMap,
   Isa,
   Op,
   Step,
   flow,
   op,
};

const LONGEST: usize = 12;

impl CodeMap<'_> {
   pub(super) fn stub(&self, target: usize) -> Option<Vec<Step>> {
      self.outlined(target, LONGEST)
   }

   pub(crate) fn outlined(&self, target: usize, most: usize) -> Option<Vec<Step>> {
      const INSN: usize = 4;
      const MOST_WITH_FRAME: usize = 48;
      if self.isa != Isa::Aarch64 {
         return None;
      }
      if !self.image.has_function_starts() {
         return self.unlisted_stub(target, true);
      }
      let callee = self.function(target)?;
      let insns = callee.size() / INSN;
      if insns > MOST_WITH_FRAME {
         return None;
      }
      let mut steps = op::decode(self.image, self.isa, target, callee.end);
      let goes = |step: &Step| matches!(step.op, Op::Jump(_) | Op::Ret | Op::Call(_) | Op::Fork(_));
      steps.truncate(steps.iter().position(goes)? + 1);
      let tail = match steps.last()?.op {
         Op::Jump(tail) => Some(tail),
         Op::Ret => None,
         _ => return None,
      };
      if insns > most && !uses_callers_frame(&steps) {
         return None;
      }
      let hop = tail.filter(|&tail| steps.len() == 1 && tail != target);
      let further = hop.and_then(|tail| self.outlined(tail, most));
      Some(further.unwrap_or(steps))
   }

   fn unlisted_stub(&self, target: usize, hops: bool) -> Option<Vec<Step>> {
      let mut steps =
         op::read_first_op(self.image, self.isa, target, target + LONGEST * 4, LONGEST);
      let ends = |step: &Step| matches!(step.op, Op::Jump(_) | Op::Ret) || flow::jumps_away(step);
      let end = steps.iter().position(ends)?;
      if steps[..end].iter().any(|step| !is_plain(step)) {
         return None;
      }
      steps.truncate(end + 1);
      if let Op::Jump(tail) = steps[end].op {
         if self.function(target).is_some_and(|own| own.holds(tail)) {
            return None;
         }
         if hops && end == 0 && tail != target {
            return self.unlisted_stub(tail, false).or(Some(steps));
         }
      }
      Some(steps)
   }
}

const fn is_plain(step: &Step) -> bool {
   let moves_stack =
      matches!(step.op, Op::Other) && step.writes == 0 && matches!(step.moved_base, Some((31, _)));
   !flow::calls(step) && !step.op.is_branch() && (step.moved_base.is_none() || moves_stack)
}

fn uses_callers_frame(steps: &[Step]) -> bool {
   const KEPT_BY_CALLEE: std::ops::RangeInclusive<u8> = 19..=28;
   let mut own = 0;
   steps.iter().any(|step| {
      let base = match step.op {
         Op::Offset { base, .. } => Some(base),
         op => {
            let read = op.loads().next().map(|(_, from)| from);
            let place = read.or_else(|| op.stores().next().map(|(_, into)| into));
            place.map(|place| place.base)
         },
      };
      let borrowed =
         base.is_some_and(|base| KEPT_BY_CALLEE.contains(&base) && own >> base & 1 == 0);
      own |= step.writes;
      borrowed
   })
}
