use std::collections::HashMap;

use crate::{
   Found,
   index::{
      Func,
      Funcs,
      Index,
      Isa,
      Native,
      Op,
      Step,
   },
   only,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub struct MemberGroup {
   pub header: usize,
   pub theme:  usize,
   pub slot:   isize,
}

pub fn member_group(ix: &Index<'_>, colors: usize) -> Found<MemberGroup> {
   if ix.isa == Isa::Aarch64 {
      return Err("arm64 not supported yet".to_owned());
   }
   let label = ix.literal(b"CHANNEL_MEMBERS_A11Y_LABEL");
   let plural = ix.literal(b"{title}, {count, plural");
   let Some(getter) = ix.function(colors).and_then(|func| {
      func.steps().iter().find_map(|step| match step.op {
         Op::Call(target) => Some(target),
         _ => None,
      })
   }) else {
      return Err("theme getter not found".to_owned());
   };
   let mut found = Vec::new();
   for func in label.iter().filter(|func| plural.iter().any(|other| other.start == func.start)) {
      let steps = func.steps();
      let Some(theme) = steps.iter().find_map(|step| match step.op {
         Op::Call(target) => Some(target),
         _ => None,
      }) else {
         continue;
      };
      if theme != getter {
         continue;
      }
      let slot = steps.iter().find_map(|step| match step.op {
         Op::Load { size: 4, offset, .. } if (0x100..0x2000).contains(&offset) => Some(offset),
         _ => None,
      });
      if let Some(slot) = slot {
         found.push(MemberGroup { header: func.start, theme, slot });
      }
   }
   found.sort();
   found.dedup();
   only(found, "member list group header")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub struct MentionAvatar {
   pub extras:  usize,
   pub inline:  usize,
   pub source:  usize,
   pub scale:   PictureScale,
   pub convert: TextCopy,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub enum PictureScale {
   Whole(usize),
   Parts {
      fixed:  usize,
      read:   usize,
      screen: usize,
      zoom:   usize,
   },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub enum TextCopy {
   Owned(usize),
   Borrowed(usize),
}

pub const ITEM_BYTES: usize = 152;

pub fn mention_avatar(ix: &Index<'_>) -> Found<MentionAvatar> {
   if ix.isa == Isa::Aarch64 {
      return Err("arm64 not supported yet".to_owned());
   }
   let mut found = Vec::new();
   for func in ix.literal(b"mention-guild-icon").iter() {
      let steps = func.steps();
      let calls = steps
         .iter()
         .enumerate()
         .filter_map(|(at, step)| match step.op {
            Op::Call(target) => Some((at, target)),
            _ => None,
         })
         .collect::<Vec<_>>();
      let Some((source, scale)) = calls.iter().enumerate().skip(1).find_map(|(n, &(at, target))| {
         steps[at.saturating_sub(3)..at]
            .iter()
            .any(|step| matches!(step.op, Op::Imm { value: 6, .. }))
            .then(|| Some((target, picture_scale(&steps, &calls[..n])?)))
            .flatten()
      }) else {
         continue;
      };
      let Some(convert) = ix.function(source).and_then(|func| text_copy(&func)) else {
         continue;
      };
      let mut inline = calls
         .iter()
         .map(|&(_, target)| target)
         .filter(|&target| ix.function(target).is_some_and(|callee| callee.start == target && is_inline(&callee)))
         .collect::<Vec<_>>();
      inline.sort_unstable();
      inline.dedup();
      if let [inline] = inline[..] {
         found.push(MentionAvatar { extras: func.start, inline, source, scale, convert });
      }
   }
   found.sort();
   found.dedup();
   only(found, "mention extras")
}

fn picture_scale(steps: &[Step], calls: &[(usize, usize)]) -> Option<PictureScale> {
   let key_before = |at: usize| {
      steps[at.saturating_sub(2)..at].iter().find_map(|step| match step.op {
         Op::Addr { target, .. } => Some(target),
         _ => None,
      })
   };
   if let [.., (_, fixed), (first, read), (second, again)] = *calls
      && read == again
      && let (Some(screen), Some(zoom)) = (key_before(first), key_before(second))
   {
      return Some(PictureScale::Parts { fixed, read, screen, zoom });
   }
   calls.last().map(|&(_, scale)| PictureScale::Whole(scale))
}

fn text_copy(func: &Func<'_>) -> Option<TextCopy> {
   let steps = func.steps();
   let (at, target) = steps.iter().enumerate().find_map(|(at, step)| match step.op {
      Op::Call(target) => Some((at, target)),
      _ => None,
   })?;
   let takes_length = steps[..at]
      .iter()
      .any(|step| matches!(step.op, Op::Load { offset: 0x10, size: 8, .. }));
   Some(if takes_length { TextCopy::Borrowed(target) } else { TextCopy::Owned(target) })
}

const COPIES_ITEM: usize = 3;

fn is_inline(func: &Func<'_>) -> bool {
   let steps = func.steps();
   let moves = steps.iter().any(|step| matches!(step.native, Native::X86(iced_x86::Mnemonic::Movsb)))
      || func.calls().iter().any(|target| func.calls().iter().filter(|other| *other == target).count() >= COPIES_ITEM);
   steps.len() <= 160
      && moves
      && steps.iter().any(|step| matches!(step.native, Native::X86(iced_x86::Mnemonic::Imul)))
      && steps.iter().any(|step| matches!(step.op, Op::Imm { value, .. } if value == ITEM_BYTES as u64))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub struct ComposerMention {
   pub user:   Option<usize>,
   pub colors: usize,
}

pub fn composer_mention(ix: &Index<'_>) -> Found<ComposerMention> {
   if ix.isa == Isa::Aarch64 {
      return Err("arm64 not supported yet".to_owned());
   }
   let user = ix.literal(b"text-area-user-mention");
   let role = ix.literal(b"text-area-role-mention");
   let mut found = Vec::new();
   for func in user.iter().filter(|func| !role.iter().any(|other| other.start == func.start)) {
      let shared = func
         .calls()
         .into_iter()
         .filter(|target| role.iter().any(|other| other.calls().contains(target)))
         .filter(|&target| ix.function(target).is_some_and(|callee| callee.start == target && is_pair(&callee)))
         .collect::<Vec<_>>();
      if let [colors] = shared[..] {
         found.push(ComposerMention { user: Some(func.start), colors });
      }
   }
   if found.is_empty() {
      found = shared_colors(ix, &user, &role)
         .into_iter()
         .map(|colors| ComposerMention { user: None, colors })
         .collect();
   }
   only(found, "composer user mention")
}

fn shared_colors(ix: &Index<'_>, user: &Funcs<'_>, role: &Funcs<'_>) -> Vec<usize> {
   let near_role = role
      .iter()
      .flat_map(Func::calls)
      .filter_map(|target| ix.function(target))
      .filter(|callee| callee.steps().len() <= 40)
      .flat_map(|callee| callee.calls())
      .collect::<Vec<_>>();
   let mut found = user
      .iter()
      .flat_map(Func::calls)
      .filter(|target| near_role.contains(target))
      .filter(|&target| ix.function(target).is_some_and(|callee| callee.start == target && is_pair(&callee)))
      .collect::<Vec<_>>();
   found.sort_unstable();
   found.dedup();
   found
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub struct MentionColor {
   pub func:  usize,
   pub kind:  isize,
   pub color: isize,
   pub span_at: Option<usize>,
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
   span_at.sort_unstable();
   span_at.dedup();
   let span_at = match span_at[..] {
      [] => None,
      [span_at] => Some(span_at),
      _ => return Err(format!("span style lookup matched {} times", span_at.len())),
   };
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

fn is_pair(func: &Func<'_>) -> bool {
   let calls = func.calls();
   calls.len() == 3 && calls[1] == calls[2] && calls[0] != calls[1] && func.steps().len() <= 40
}

fn is_span_at(func: &Func<'_>) -> bool {
   let steps = func.steps();
   steps.len() <= 40
      && steps.iter().any(|step| matches!(step.native, Native::X86(iced_x86::Mnemonic::Movsb)))
      && steps.iter().any(|step| matches!(step.native, Native::X86(iced_x86::Mnemonic::Imul)))
}

fn shape(func: &Func<'_>, span_at: Option<usize>) -> Option<MentionColor> {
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
