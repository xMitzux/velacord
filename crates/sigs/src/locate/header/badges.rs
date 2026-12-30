use crate::{
   index::{
      CodeMap,
      Func,
      Op,
      flow,
   },
   pick::Pick,
};

const WORD: isize = 8;

#[derive(
   Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub struct Badges {
   pub func: usize,
   pub tag:  usize,
   pub icon: usize,
   pub size: usize,
}

pub(super) fn badges(ix: &CodeMap<'_>, builders: &[usize], child_node: usize) -> Option<Badges> {
   let builders = builders.iter().filter_map(|&builder| ix.func(builder).ok());
   let parents = builders.flat_map(|builder| builder.plain_callers().starts());
   let parents = parents.settled();
   let found = if let Some(&parent) = parents.first() {
      let steps = ix.func(parent).ok()?.plain_steps();
      let callees = steps.iter().filter_map(|step| step.op.callee()).settled();
      let beside = callees
         .into_iter()
         .filter_map(|callee| ix.func(callee).ok())
         .filter(|func| func.plain_callers().starts() == parents);
      beside
         .filter_map(|func| fields(&func, child_node))
         .collect::<Vec<_>>()
   } else {
      let rows = ix.literal(b"compact-avatar");
      let users = ix.func(child_node).ok()?.plain_callers();
      let in_rows = users.filter(|func| !func.plain_callers().and(&rows).is_empty());
      in_rows
         .iter()
         .filter_map(|func| fields(func, child_node))
         .collect()
   };
   found.into_iter().agreed("header badges").ok()
}

fn fields(func: &Func<'_>, child_node: usize) -> Option<Badges> {
   const FIELDS: [isize; 4] = [0, WORD, 2 * WORD, 3 * WORD];
   let item = func.index().isa.arg(0)?;
   let steps = func.plain_steps();
   let adds = steps
      .iter()
      .any(|step| step.op.goes_to() == Some(child_node));
   let kept = steps.iter().filter(|_| adds).find_map(|step| {
      match step.op {
         Op::Move { dst, src } if src == item => Some(dst),
         _ => None,
      }
   })?;
   let first_call = steps.iter().position(flow::calls).unwrap_or(steps.len());
   let words = steps.iter().enumerate().filter_map(|(at, step)| {
      let (_, from) = step.op.loads_word()?;
      let of_item = from.base == kept || from.base == item && at <= first_call;
      (of_item && from.disp > 0).then_some(from.disp)
   });
   let words = words.collect::<Vec<_>>();
   let tag = *words.first()?;
   if words.iter().copied().settled() != FIELDS.map(|field| tag + field) {
      return None;
   }
   let read = steps.iter().filter_map(|step| {
      let load = step.op.load().map(|(_, from)| from);
      load.or_else(|| Some(step.op.compares()?.0))
   });
   let last = read
      .filter(|place| place.base == kept)
      .map(|place| place.disp)
      .max()?;
   Some(Badges {
      func: func.start,
      tag:  usize::try_from(tag).ok()?,
      icon: usize::try_from(tag + 2 * WORD).ok()?,
      size: usize::try_from(last + WORD).ok()? & !7,
   })
}
