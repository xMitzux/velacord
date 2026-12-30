use crate::{
   Found,
   index::{
      CodeMap,
      Op,
      flow,
   },
};

const POINTER: &[u8] = b"pointer";
const EMOJI: &[u8] = b"emoji";
const COUNT: &[u8] = b"count";
const CHILD_LISTS: usize = 3;
const INNER_LIST: usize = 1;
const STYLED_AFTER_COUNT: isize = 12;
pub const PILL_KINDS: usize = 2;

#[derive(
   Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub struct ReactionPill {
   pub render:   usize,
   pub inner:    usize,
   pub builders: [usize; PILL_KINDS],
   pub count:    usize,
}

fn count_field(ix: &CodeMap<'_>, calls: &[(usize, usize)]) -> Option<usize> {
   let reaction = ix.isa.arg(1)?;
   let mut found = Vec::new();
   for &(_, callee) in calls {
      let Ok(part) = ix.func(callee) else {
         continue;
      };
      let (mut words, mut flags) = (Vec::new(), Vec::new());
      flow::follow(ix.isa, &part.steps(), reaction, |step, holds| {
         if let Op::Load {
            base,
            disp: disp @ 1..,
            size,
            ..
         } = step.op
            && holds(base)
         {
            match size {
               8 => words.push(disp),
               1 => flags.push(disp),
               _ => {},
            }
         }
      });
      found.extend(
         words
            .into_iter()
            .filter(|word| flags.contains(&(word + STYLED_AFTER_COUNT))),
      );
   }
   crate::only(found, "reaction count field")
      .ok()
      .and_then(|count| usize::try_from(count).ok())
}

pub fn reaction_pill(ix: &CodeMap<'_>) -> Found<ReactionPill> {
   let pills = ix.literal(EMOJI).and(&ix.literal(COUNT));
   let builders = ix.literal(POINTER).and(&pills);
   let is_pill = |start: usize| pills.iter().any(|pill| pill.start == start);
   let mut found = Vec::new();
   for builder in builders.iter() {
      let mut callees = builder.calls();
      crate::distinct(&mut callees);
      for callee in callees {
         let Ok(render) = ix.func(callee) else {
            continue;
         };
         let mut callers = render
            .callers()
            .iter()
            .map(|caller| caller.start)
            .collect::<Vec<_>>();
         crate::distinct(&mut callers);
         let Ok(builders) = <[usize; PILL_KINDS]>::try_from(callers) else {
            continue;
         };
         if !builders.iter().all(|&caller| is_pill(caller)) {
            continue;
         }
         let returned = render
            .steps()
            .iter()
            .find(|step| step.op == Op::Ret)
            .map_or(render.end, |step| step.at);
         let calls = render
            .calls_near()
            .into_iter()
            .filter(|&(at, _)| at < returned)
            .collect::<Vec<_>>();
         let mut targets = calls.iter().map(|&(_, target)| target).collect::<Vec<_>>();
         crate::distinct(&mut targets);
         let lists = targets
            .into_iter()
            .filter(|&target| {
               calls.iter().filter(|&&(_, other)| other == target).count() == CHILD_LISTS
            })
            .collect::<Vec<_>>();
         let [list] = lists[..] else {
            continue;
         };
         let sites = calls
            .iter()
            .filter(|&&(_, target)| target == list)
            .map(|&(at, _)| at)
            .collect::<Vec<_>>();
         let Some(count) = count_field(ix, &calls) else {
            continue;
         };
         found.push(ReactionPill {
            render: render.start,
            inner: sites[INNER_LIST],
            builders,
            count,
         });
      }
   }
   crate::distinct(&mut found);
   crate::one("reaction pill render", &found)
}
