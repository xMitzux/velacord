use std::collections::HashMap;

use crate::{
   Found,
   index::{
      Func,
      Index,
      Op,
      Step,
   },
   locate::{
      Copied,
      copies,
      gpui::anchored,
      gpui_layout::handler_store,
      regs_of,
      settings::Push,
   },
};

const ANCHOR: &[u8] = b"devtools-krisp-model-override";
const OPTIONS: usize = 3;
const BLOB: usize = 0x400;
const LEN: isize = 0x10;
const OPTION_LEAST: usize = 0x40;

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct Select {
   pub new:         usize,
   pub options:     usize,
   pub value:       usize,
   pub into_any:    usize,
   pub option_new:  usize,
   pub option_push: Push,
   pub size:        usize,
   pub option_size: usize,
   pub on_change:   usize,
}

pub fn select(ix: &Index<'_>) -> Found<Select> {
   let (page, anchor, hit) = anchored(ix, ANCHOR)?;
   let steps = page.steps();
   let calls = page.calls_at();
   let loads_between = |from: usize, to: usize| {
      steps
         .iter()
         .filter(move |step| (from..to).contains(&step.at))
         .filter_map(|step| {
            match step.op {
               Op::Addr { target, .. } => Some(target),
               _ => None,
            }
         })
   };
   let split = calls.partition_point(|&(site, _)| site < anchor);
   let (before, after) = calls.split_at(split);

   let &[(new_site, new), ref rest @ ..] = after else {
      return Err("the Krisp model picker makes no calls".to_owned());
   };
   let mut previous = new_site;
   let mut built = Vec::new();
   let mut into_any = None;
   for &(site, callee) in rest {
      let loads = loads_between(previous, site).collect::<Vec<_>>();
      previous = site;
      if loads.iter().any(|&target| ix.location_at(target).is_some()) {
         into_any = Some(callee);
         break;
      }
      if !loads
         .iter()
         .any(|target| (hit..hit + BLOB).contains(target))
      {
         built.push(callee);
      }
   }
   let into_any = into_any.ok_or("Select::into_any_element not found")?;
   let (_, size) = built
      .iter()
      .find_map(|&callee| handler_store(ix, callee))
      .ok_or("Select::on_change not found")?;
   let moves = moves(ix, &page, size);
   built.retain(|callee| !moves.contains(callee));
   let (change_at, (on_change, _)) = built
      .iter()
      .enumerate()
      .find_map(|(at, &callee)| Some((at, handler_store(ix, callee)?)))
      .ok_or("Select::on_change not found")?;
   let [label, options, ..] = built[..] else {
      return Err("Select's label and options setters not found".to_owned());
   };
   let moves_select = |setter: usize| -> Found<bool> {
      let steps = ix.func(setter)?.flat_steps();
      let regs = regs_of(ix, &steps);
      Ok(copies(ix, &steps, &regs)
         .iter()
         .any(|copy| copy.len == size))
   };
   let value = *built[..change_at]
      .iter()
      .rev()
      .find(|&&callee| moves_select(callee).is_ok_and(|moved| moved))
      .ok_or("Select::value not found")?;
   for (what, setter) in [("label", label), ("options", options)] {
      if !moves_select(setter)? {
         return Err(format!(
            "Select::{what} doesn't move a {size:#x}-byte Select"
         ));
      }
   }

   let mut pairs = HashMap::<(usize, usize), usize>::new();
   for pair in before.windows(2) {
      *pairs.entry((pair[0].1, pair[1].1)).or_default() += 1;
   }
   let flat = page.flat_steps();
   let page_regs = regs_of(ix, &flat);
   let page_copies = copies(ix, &flat, &page_regs);
   let found = pairs
      .into_iter()
      .filter(|&(_, count)| count >= OPTIONS)
      .filter_map(|((option_new, option_push), _)| {
         let steps = ix.func(option_push).ok()?.flat_steps();
         let counts = steps
            .iter()
            .any(|step| matches!(step.op, Op::Store { offset: LEN, size: 8, .. }));
         if !counts {
            let size = pushed_inline(&flat, &page_copies, option_push)?;
            return Some((option_new, Push::Inline { grow: option_push }, size));
         }
         let regs = regs_of(ix, &steps);
         let [copy] = copies(ix, &steps, &regs)[..] else {
            return None;
         };
         (copy.len >= OPTION_LEAST).then_some((option_new, Push::Call(option_push), copy.len))
      })
      .collect::<Vec<_>>();
   let &[(option_new, option_push, option_size)] = &found[..] else {
      return Err(format!("{} SelectOption builders", found.len()));
   };

   Ok(Select {
      new,
      options,
      value,
      into_any,
      option_new,
      option_push,
      size,
      option_size,
      on_change,
   })
}

fn pushed_inline(steps: &[Step], copies: &[Copied], grow: usize) -> Option<usize> {
   const REACH: usize = 12;
   let sizes = steps
      .iter()
      .enumerate()
      .filter(|(_, step)| step.op == Op::Call(grow))
      .map(|(at, _)| {
         let copy = copies
            .iter()
            .find(|copy| (at + 1..=at + REACH).contains(&copy.step))?;
         if steps[at + 1..copy.step]
            .iter()
            .any(|step| matches!(step.op, Op::Call(_)))
         {
            return None;
         }
         let counted = steps[copy.step + 1..]
            .iter()
            .take(REACH)
            .any(|step| matches!(step.op, Op::Store { size: 8, .. }));
         (counted && copy.len >= OPTION_LEAST).then_some(copy.len)
      })
      .collect::<Option<Vec<_>>>()?;
   let &size = sizes.first()?;
   (sizes.len() >= OPTIONS && sizes.iter().all(|&other| other == size)).then_some(size)
}

fn moves(ix: &Index<'_>, page: &Func<'_>, size: usize) -> Vec<usize> {
   let flat = page.flat_steps();
   let regs = regs_of(ix, &flat);
   copies(ix, &flat, &regs)
      .iter()
      .filter(|copy| copy.len == size)
      .filter_map(|copy| {
         match flat[copy.step].op {
            Op::Call(target) | Op::Jump(target) => Some(target),
            _ => None,
         }
      })
      .collect()
}
