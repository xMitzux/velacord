use crate::{
   Found,
   index::{
      Func,
      Index,
      Op,
      RegSet,
      Step,
   },
   pick::Pick,
};

const TOKEN: usize = 4;

pub(super) struct Colors {
   pub get_mut: usize,
   pub size:    usize,
}

pub(super) fn colors(ix: &Index<'_>) -> Found<Colors> {
   const TOKENS: [&[u8]; 6] = [
      b"background-base-lowest",
      b"background-brand",
      b"text-default",
      b"activity-timebar-progress-background",
      b"android-navigation-scrim-background",
      b"badge-premium-background-gradient-end",
   ];
   let users = ix.funcs(TOKENS.iter().flat_map(|token| ix.text_uses(token)));
   let lookups = users.into_iter().filter_map(|func| {
      let last = last_token(ix, &func.flat_steps())?;
      Some((func, (last + TOKEN).next_multiple_of(8)))
   });
   let lookups = lookups.collect::<Vec<_>>();
   let written = lookups.iter().filter(|(func, _)| is_written(ix, func));
   let get_mut = written.lone().or_else(|| {
      let reads =
         |(func, _): &&(Func<'_>, usize)| func.has(|op| matches!(op, Op::Load { size: 4, .. }));
      let (reading, plain) = lookups.iter().partition::<Vec<_>, _>(reads);
      plain.into_iter().lone().filter(|_| reading.len() <= 1)
   });
   let &(func, size) = get_mut.ok_or_else(|| {
      let lookups = lookups.iter().map(|(func, _)| func).collect::<Vec<_>>();
      format!("SemanticColors::get_mut is not clear among {lookups:?}")
   })?;
   Ok(Colors {
      get_mut: func.start,
      size,
   })
}

fn last_token(ix: &Index<'_>, steps: &[Step]) -> Option<usize> {
   const TOKENS: std::ops::Range<usize> = TOKEN..0x10_000;
   const FEWEST: usize = 0x400;
   const GAPS: usize = 0x20;
   let offsets = steps.iter().filter_map(|step| {
      match step.op {
         Op::Offset { base, offset, .. } if base != ix.isa.sp() => usize::try_from(offset).ok(),
         _ => None,
      }
   });
   let tokens = offsets
      .filter(|offset| TOKENS.contains(offset) && offset.is_multiple_of(TOKEN))
      .settled();
   let last = *tokens.last()?;
   (last >= FEWEST && tokens.len() * TOKEN + GAPS >= last).then_some(last)
}

fn is_written(ix: &Index<'_>, lookup: &Func<'_>) -> bool {
   const NEAR: usize = 8;
   lookup.callers().iter().any(|caller| {
      let steps = caller.steps();
      let looked_up = (0..steps.len()).filter(|&at| steps[at].op == Op::Call(lookup.start));
      let mut behind = looked_up.map(|at| steps[at + 1..].iter().take(NEAR));
      behind.any(|behind| {
         let mut color = RegSet::of(ix.isa.ret());
         let mut behind = behind.take_while(|step| step.op.callee().is_none());
         behind.any(|step| {
            let into = step.op.store().map(|(_, into)| into);
            let writes =
               into.is_some_and(|into| color.has(into.base) && (into.offset, into.size) == (0, 4));
            color.pass(ix.isa, step);
            writes
         })
      })
   })
}

impl Colors {
   pub(super) fn table_size(
      &self,
      ix: &Index<'_>,
      drop: usize,
      arc_colors_data: usize,
   ) -> Found<usize> {
      const DEPTH: usize = 3;
      const MOST_EXTRA: usize = 0x40;
      let sizes = self.size..=self.size + MOST_EXTRA;
      let dropped = ix.reached(drop, usize::MAX, DEPTH).into_iter();
      let mut numbers = dropped.flat_map(|func| {
         let steps = func.steps().into_iter();
         steps.filter_map(|step| step.op.constant())
      });
      let table = numbers.find_map(|(_, freed)| {
         let table = usize::try_from(freed).ok()?.checked_sub(arc_colors_data)?;
         (sizes.contains(&table) && table.is_multiple_of(8)).then_some(table)
      });
      table.ok_or_else(|| format!("{drop:#x} frees no table of Discord's colors"))
   }
}
