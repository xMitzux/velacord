use std::collections::{
   BTreeMap,
   BTreeSet,
};

use crate::{
   Found,
   index::{
      CodeMap,
      Func,
      Isa,
      Op,
      flow::{
         Val,
         walk,
      },
   },
};

const ID: &[u8] = b"post-bar-stuck";
const FILL: &[u8] = b"post-bar-fill";

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PostBar {
   pub named: usize,
   pub style: usize,
}

pub fn post_bar(ix: &CodeMap<'_>) -> Found<PostBar> {
   if ix.isa == Isa::Aarch64 {
      return Err("arm64 not supported yet".to_owned());
   }
   let (Some(id_arg), Some(len_arg)) = (ix.isa.arg(1), ix.isa.arg(2)) else {
      return Err("no argument registers".to_owned());
   };
   let mut found = Vec::new();
   let hits = ix.text(ID).into_iter();
   for (hit, func) in hits.flat_map(|hit| {
      ix.loaders(hit..hit + 1)
         .into_iter()
         .map(move |func| (hit, func))
   }) {
      walk(ix.isa, &func.flat_steps(), |_, step, regs| {
         let named = [id_arg, len_arg].map(|arg| regs[usize::from(arg)]);
         if let Op::Call(callee) = step.op
            && named == [Val::Addr(hit), Val::Imm(ID.len() as u64)]
            && super::rows::hookable(ix, step)
         {
            found.push((func.start, step.at, callee));
         }
      });
   }
   let (bar, named, namer) = crate::only(found, "post bar name call")?;
   let opens = calls(ix.function(namer));
   let mut reach = BTreeMap::<usize, usize>::new();
   for setter in calls(ix.function(bar)).into_iter().collect::<BTreeSet<_>>() {
      if setter == namer {
         continue;
      }
      for inner in calls(ix.function(setter))
         .into_iter()
         .collect::<BTreeSet<_>>()
      {
         if inner != namer
            && !opens.contains(&inner)
            && first_call(ix.function(inner)).is_some_and(|first| opens.contains(&first))
         {
            *reach.entry(inner).or_default() += 1;
         }
      }
   }
   let most = reach.values().copied().max().unwrap_or_default();
   let style = reach
      .into_iter()
      .filter_map(|(inner, setters)| (setters == most).then_some(inner))
      .collect();
   Ok(PostBar {
      named,
      style: crate::only(style, "post bar style access")?,
   })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PostFill {
   pub shown: usize,
   pub drawn: usize,
   pub empty: usize,
}

pub fn post_fill(ix: &CodeMap<'_>) -> Found<PostFill> {
   let bar = post_bar(ix)?;
   let bar = ix
      .function(bar.named)
      .ok_or("the post bar has no function")?;
   let rows = bar
      .callers()
      .into_iter()
      .map(|func| func.start)
      .collect::<BTreeSet<_>>();
   let (Some(id_arg), Some(len_arg)) = (ix.isa.arg(1), ix.isa.arg(2)) else {
      return Err("no argument registers".to_owned());
   };
   let mut found = Vec::new();
   for hit in ix.text(FILL) {
      for func in ix.loaders(hit..hit + 1) {
         let shown = func
            .calls_at()
            .into_iter()
            .filter(|(_, callee)| rows.contains(callee))
            .map(|(at, _)| at)
            .collect::<Vec<_>>();
         let [shown] = shown[..] else {
            continue;
         };
         let mut before = None;
         walk(ix.isa, &func.flat_steps(), |_, step, regs| {
            let Op::Call(callee) = step.op else {
               return;
            };
            if regs[usize::from(id_arg)] == Val::Addr(hit)
               && regs[usize::from(len_arg)] == Val::Imm(FILL.len() as u64)
               && let Some(empty) = before
            {
               found.push((shown, callee, empty));
            }
            before = Some(callee);
         });
      }
   }
   crate::distinct(&mut found);
   let (shown, wrapper, empty) = crate::only(found, "post bar fill")?;
   let drawn = calls(ix.function(wrapper))
      .into_iter()
      .filter_map(|callee| Some((ix.function(callee)?.callers().into_iter().count(), callee)))
      .min()
      .map(|(_, callee)| callee)
      .ok_or("the post bar fill calls nothing")?;
   Ok(PostFill {
      shown,
      drawn,
      empty,
   })
}

fn calls(func: Option<Func<'_>>) -> Vec<usize> {
   func.map(|func| func.calls()).unwrap_or_default()
}

fn first_call(func: Option<Func<'_>>) -> Option<usize> {
   func?.steps().iter().find_map(|step| {
      match step.op {
         Op::Call(target) => Some(target),
         _ => None,
      }
   })
}
