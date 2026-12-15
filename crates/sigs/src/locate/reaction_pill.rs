use crate::{
   Found,
   index::Index,
};

const POINTER: &[u8] = b"pointer";
const EMOJI: &[u8] = b"emoji";
const COUNT: &[u8] = b"count";
const CHILD_LISTS: usize = 3;
const INNER_LIST: usize = 1;
pub const PILL_KINDS: usize = 2;

#[derive(
   Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub struct ReactionPill {
   pub render:   usize,
   pub inner:    usize,
   pub builders: [usize; PILL_KINDS],
}

pub fn reaction_pill(ix: &Index<'_>) -> Found<ReactionPill> {
   let pills = ix.literal(EMOJI).and(&ix.literal(COUNT));
   let builders = ix.literal(POINTER).and(&pills);
   let is_pill = |start: usize| pills.iter().any(|pill| pill.start == start);
   let mut found = Vec::new();
   for builder in builders.iter() {
      let mut callees = builder.calls();
      callees.sort_unstable();
      callees.dedup();
      for callee in callees {
         let Ok(render) = ix.func(callee) else {
            continue;
         };
         let mut callers = render
            .callers()
            .iter()
            .map(|caller| caller.start)
            .collect::<Vec<_>>();
         callers.sort_unstable();
         callers.dedup();
         let Ok(builders) = <[usize; PILL_KINDS]>::try_from(callers) else {
            continue;
         };
         if !builders.iter().all(|&caller| is_pill(caller)) {
            continue;
         }
         let calls = render.calls_at();
         let mut targets = calls.iter().map(|&(_, target)| target).collect::<Vec<_>>();
         targets.sort_unstable();
         targets.dedup();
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
         found.push(ReactionPill {
            render: render.start,
            inner: sites[INNER_LIST],
            builders,
         });
      }
   }
   found.sort_unstable();
   found.dedup();
   crate::one("reaction pill render", &found)
}
