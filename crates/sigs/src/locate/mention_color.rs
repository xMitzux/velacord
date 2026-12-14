use std::collections::HashMap;

use crate::{
   Found,
   index::{
      Func,
      Index,
      Isa,
      Native,
      Op,
   },
   only,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub struct MentionColor {
   pub func:  usize,
   pub kind:  isize,
   pub color: isize,
   pub span_at: usize,
   pub rgb:   usize,
}

pub fn mention_color(ix: &Index<'_>) -> Found<MentionColor> {
   if ix.isa == Isa::Aarch64 {
      return Err("arm64 not supported yet".to_owned());
   }
   let trees = ix.literal(b"mention-pill");
   let mut span_at = Vec::new();
   for target in trees.iter().flat_map(Func::calls) {
      if let Some(func) = ix.function(target)
         && func.start == target
         && is_span_at(&func)
      {
         span_at.push(target);
      }
   }
   let span_at = only(span_at, "span style lookup")?;
   let mut found = Vec::new();
   for style in trees.iter().flat_map(Func::calls) {
      let Some(style) = ix.function(style) else {
         continue;
      };
      for target in style.calls() {
         if let Some(func) = ix.function(target)
            && func.start == target
            && let Some(layout) = shape(&func, span_at)
         {
            found.push(layout);
         }
      }
   }
   only(found, "mention text color")
}

fn is_span_at(func: &Func<'_>) -> bool {
   let steps = func.steps();
   steps.len() <= 40
      && steps.iter().any(|step| matches!(step.native, Native::X86(iced_x86::Mnemonic::Movsb)))
      && steps.iter().any(|step| matches!(step.native, Native::X86(iced_x86::Mnemonic::Imul)))
}

fn shape(func: &Func<'_>, span_at: usize) -> Option<MentionColor> {
   let steps = func.steps();
   if steps.len() > 160 {
      return None;
   }
   let kind = steps.windows(2).find_map(|pair| {
      match (pair[0].op, pair[1].op) {
         (Op::Load { reg, offset, size: 4, .. }, Op::Cmp { reg: cmp, value })
            if reg == cmp && (value == 0xFFFF_FFFF || value == u64::MAX) =>
         {
            Some(offset)
         },
         _ => None,
      }
   })?;
   let mut counts: HashMap<usize, usize> = HashMap::new();
   for step in &steps {
      if let Op::Call(target) = step.op {
         *counts.entry(target).or_default() += 1;
      }
   }
   let pair = counts.iter().find(|&(_, &n)| n == 2).map(|(&t, _)| t)?;
   if !counts.values().any(|&n| n >= 3) {
      return None;
   }
   let mut color = None;
   for (at, step) in steps.iter().enumerate() {
      if step.op == Op::Call(pair) {
         color = steps[at.saturating_sub(6)..at].iter().find_map(|s| {
            match s.op {
               Op::Load { offset, size: 4, .. } if offset > kind => Some(offset),
               _ => None,
            }
         });
         break;
      }
   }
   Some(MentionColor {
      func: func.start,
      kind,
      color: color?,
      span_at,
      rgb: pair,
   })
}

pub const LINKS_PTR: usize = 0x38;
pub const LINKS_LEN: usize = 0x40;
pub const LINK_BYTES: usize = 80;
pub const LINK_TAG: usize = 16;
pub const LINK_ID: usize = 24;
pub const USER_LINK: u32 = 6;
