use crate::{
   Found,
   index::{
      BlockCopy,
      Body,
      CodeMap,
      Place,
      Step,
   },
   locate::{
      gpui::Landmark,
      gpui_layout::where_handler_goes,
      parts::{
         Choice,
         Element,
      },
      settings::Push,
   },
   pick::Pick,
};

const OPTIONS: usize = 3;
const OPTION_MINIMUM: usize = 0x40;

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct Select {
   pub element: Element,
   pub option:  Choice,
   pub push:    Push,
   pub fill:    usize,
   pub choose:  usize,
   pub changed: usize,
}

pub fn select(ix: &CodeMap<'_>) -> Found<Select> {
   const BLOB: usize = 0x400;
   let id = Landmark::of(ix, b"devtools-krisp-model-override")?;
   let (page, text) = (&id.func, id.text);
   let steps = page.steps();
   let calls = page.calls_near();
   let (before, after) = calls.split_at(calls.partition_point(|&(site, _)| site < id.site));
   let (new, setters) = after
      .split_first()
      .ok_or("picking a Krisp model calls nothing")?;

   let (mut previous, mut built, mut into_any) = (new.0, Vec::new(), None);
   for &(site, callee) in setters {
      let between = steps
         .iter()
         .filter(|step| (previous..site).contains(&step.at));
      let mut loads = between.filter_map(|step| Some(step.op.address()?.1));
      if loads.clone().any(|at| ix.source_place(at).is_some()) {
         into_any = Some(callee);
         break;
      }
      if !loads.any(|at| (text..text + BLOB).contains(&at)) {
         built.push(callee);
      }
      previous = site;
   }
   let into_any = into_any.ok_or("nothing turns a Select into an element")?;
   let mut handlers = built
      .iter()
      .filter_map(|&callee| where_handler_goes(ix, callee));
   let (_, bytes) = handlers
      .next()
      .ok_or("nothing looks like Select::on_change")?;

   let page = page.flat_body();
   let copies = page.copies(ix).collect::<Vec<_>>();
   let moves = copies.iter().filter(|copy| copy.len == bytes);
   let moves = moves.filter_map(|copy| page.steps[copy.at].op.goes_to());
   let moves = moves.collect::<Vec<_>>();
   built.retain(|callee| !moves.contains(callee));
   let (change, changed) = built
      .iter()
      .enumerate()
      .find_map(|(at, &callee)| Some((at, where_handler_goes(ix, callee)?.0)))
      .ok_or("nothing looks like Select::on_change")?;
   let &[label, fill, ..] = &built[..] else {
      return Err("what sets a Select's label and options is missing".to_owned());
   };
   let moves_select = |setter: &usize| {
      let body = ix.func(*setter).map(|func| func.flat_body());
      body.is_ok_and(|body| body.copies(ix).any(|copy| copy.len == bytes))
   };
   if ![label, fill].iter().all(moves_select) {
      return Err(format!(
         "a setter doesn't move all {bytes:#x} bytes of its Select"
      ));
   }
   let mut values = built[..change].iter().rev();
   let choose = values.find(|setter| moves_select(setter));

   let pairs = before.windows(2).map(|pair| (pair[0].1, pair[1].1)).tally();
   let repeated = pairs.into_iter().filter(|&(count, _)| count >= OPTIONS);
   let options_built = repeated.filter_map(|(_, (make, push))| {
      let (push, bytes) = pushed(ix, &page, &copies, push)?;
      Some((Choice { make, bytes }, push))
   });
   let (option, push) = options_built.single("SelectOption builder")?;
   Ok(Select {
      element: Element {
         make: new.1,
         finish: into_any,
         bytes,
      },
      option,
      push,
      fill,
      choose: *choose.ok_or("nothing looks like Select::value")?,
      changed,
   })
}

fn pushed(
   ix: &CodeMap<'_>,
   page: &Body,
   copies: &[BlockCopy],
   push: usize,
) -> Option<(Push, usize)> {
   const LEN: isize = 0x10;
   let body = ix.func(push).ok()?.flat_body();
   let counts = |step: &Step| {
      let store = step.op.store();
      store.is_some_and(|(_, place)| place == Place::word(place.base, LEN))
   };
   if !body.steps.iter().any(counts) {
      return Some((
         Push::Inline { grow: push },
         pushed_inline(page, copies, push)?,
      ));
   }
   let copy = body.copies(ix).lone()?;
   (copy.len >= OPTION_MINIMUM).then_some((Push::Call(push), copy.len))
}

fn pushed_inline(page: &Body, copies: &[BlockCopy], grow: usize) -> Option<usize> {
   const REACH: usize = 12;
   let steps = &page.steps;
   let grows = (0..steps.len()).filter(|&at| steps[at].op.callee() == Some(grow));
   let sizes = grows.map(|at| {
      let copy = copies
         .iter()
         .find(|copy| (at + 1..=at + REACH).contains(&copy.at))?;
      let straight = steps[at + 1..copy.at]
         .iter()
         .all(|step| step.op.callee().is_none());
      let mut next = steps[copy.at + 1..].iter().take(REACH);
      let counted = next.any(|step| step.op.store().is_some_and(|(_, place)| place.size == 8));
      (straight && counted && copy.len >= OPTION_MINIMUM).then_some(copy.len)
   });
   let sizes = sizes.collect::<Option<Vec<_>>>()?;
   Some(sizes)
      .filter(|sizes| sizes.len() >= OPTIONS)?
      .into_iter()
      .alike("SelectOption size")
      .ok()
}
