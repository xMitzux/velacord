use std::collections::HashMap;

use iced_x86::{
   Decoder,
   DecoderOptions,
   Instruction,
   Mnemonic,
   OpKind,
   Register,
};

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

const CALLS_BETWEEN_READS: usize = 2;

fn picture_scale(steps: &[Step], calls: &[(usize, usize)]) -> Option<PictureScale> {
   let key_before = |at: usize| {
      steps[at.saturating_sub(2)..at].iter().find_map(|step| match step.op {
         Op::Addr { target, .. } => Some(target),
         _ => None,
      })
   };
   if let [earlier @ .., (second, read)] = calls
      && let Some(at) = earlier.iter().rposition(|(_, target)| target == read)
      && earlier.len() - at <= CALLS_BETWEEN_READS
      && let Some(&(_, fixed)) = at.checked_sub(1).and_then(|at| earlier.get(at))
      && let (Some(screen), Some(zoom)) = (key_before(earlier[at].0), key_before(*second))
   {
      return Some(PictureScale::Parts { fixed, read: *read, screen, zoom });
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
   let through_imports = steps
      .iter()
      .filter(|step| step.op == Op::Other && matches!(step.native, Native::X86(iced_x86::Mnemonic::Call)))
      .count();
   let moves = through_imports >= COPIES_ITEM
      || steps.iter().any(|step| matches!(step.native, Native::X86(iced_x86::Mnemonic::Movsb)))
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
   #[serde(default)]
   pub run:   Option<TextRun>,
   pub rgb:   usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub struct TextRun {
   pub style: usize,
   pub model: isize,
   pub start: isize,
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
   let mut found = only(found, "mention text color")?;
   if found.span_at.is_none() {
      found.run = text_run(ix, &trees, found.func).ok();
   }
   Ok(found)
}

const SPAN_BYTES: u64 = 0x68;
const SPANS: i64 = 0x20;
const SPANS_LEN: i64 = 0x28;
const LOOP_INSNS: usize = 90;
const ARG_INSNS: usize = 12;
const ENTRY_INSNS: usize = 60;

fn text_run(ix: &Index<'_>, trees: &Funcs<'_>, color: usize) -> Found<TextRun> {
   let mut found = Vec::new();
   for tree in trees.iter() {
      let mut styles = tree.calls();
      styles.sort_unstable();
      styles.dedup();
      styles.retain(|&style| {
         ix.function(style).is_some_and(|func| {
            func.start == style
               && func.calls().contains(&color)
               && func.callers().iter().all(|caller| caller.start == tree.start)
         })
      });
      for style in styles {
         let calls = tree
            .steps()
            .iter()
            .filter(|step| step.op == Op::Call(style))
            .map(|step| step.at)
            .collect::<Vec<_>>();
         if let [call] = calls[..]
            && let Some((model, start)) = run_slots(ix, tree.start, tree.end, call)
         {
            crate::locate::entry_hookable(ix, style)?;
            found.push(TextRun { style, model, start });
         }
      }
   }
   only(found, "mention text run")
}

fn slot(insn: &Instruction, operand: u32) -> Option<(Register, i64)> {
   (insn.op_kind(operand) == OpKind::Memory
      && insn.memory_index() == Register::None
      && insn.memory_base().is_gpr64())
   .then(|| (insn.memory_base(), insn.memory_displacement64().cast_signed()))
}

fn writes(insn: &Instruction, register: Register) -> bool {
   insn.op_count() > 0
      && insn.op_kind(0) == OpKind::Register
      && insn.op0_register().full_register() == register
      && !matches!(insn.mnemonic(), Mnemonic::Cmp | Mnemonic::Test | Mnemonic::Push)
}

fn stores(insn: &Instruction, at: (Register, i64)) -> bool {
   let Some((base, offset)) = insn.op_count().gt(&0).then(|| slot(insn, 0)).flatten() else {
      return false;
   };
   let size = insn.memory_size().size().max(1) as i64;
   base == at.0
      && offset < at.1 + 8
      && at.1 < offset + size
      && !matches!(insn.mnemonic(), Mnemonic::Cmp | Mnemonic::Test | Mnemonic::Push | Mnemonic::Call | Mnemonic::Jmp)
}

fn run_slots(ix: &Index<'_>, start: usize, end: usize, call: usize) -> Option<(isize, isize)> {
   let spans = Register::RAX + u32::from(ix.isa.arg(1)?);
   let code = ix.image.read(start, end.checked_sub(start)?)?;
   let insns = Decoder::with_ip(64, code, start as u64, DecoderOptions::NONE)
      .into_iter()
      .collect::<Vec<_>>();
   let call = insns.iter().position(|insn| insn.ip() == call as u64)?;
   let span = insns[call.saturating_sub(ARG_INSNS)..call]
      .iter()
      .rev()
      .find(|insn| writes(insn, spans))
      .filter(|insn| insn.mnemonic() == Mnemonic::Lea)
      .and_then(|insn| slot(insn, 1))?;
   let frame = span.0;
   let first = call.saturating_sub(LOOP_INSNS);
   let (counted, model) = (first..call).rev().find_map(|at| {
      let insn = &insns[at];
      let (base, offset) = slot(insn, 1).filter(|_| insn.mnemonic() == Mnemonic::Mov)?;
      (offset == SPANS_LEN && base != frame).then_some((at, base))
   })?;
   let looped = &insns[counted..call];
   let strided = looped
      .iter()
      .any(|insn| insn.mnemonic() == Mnemonic::Imul && insn.op_count() == 3 && insn.immediate(2) == SPAN_BYTES);
   let listed = looped
      .iter()
      .any(|insn| insn.mnemonic() == Mnemonic::Mov && slot(insn, 1) == Some((model, SPANS)));
   let copied = looped.iter().any(|insn| {
      insn.mnemonic() == Mnemonic::Lea && insn.op0_register() == Register::RDI && slot(insn, 1) == Some(span)
   });
   if !strided || !listed || !copied {
      return None;
   }
   let added = looped.iter().position(|insn| {
      insn.mnemonic() == Mnemonic::Add
         && insn.op_kind(1) == OpKind::Memory
         && insn.memory_index() != Register::None
         && insn.op0_register().is_gpr64()
   })?;
   let sum = looped[added].op0_register();
   let compare = looped.get(added + 1).filter(|insn| insn.mnemonic() == Mnemonic::Cmp)?;
   if compare.op_kind(1) != OpKind::Register
      || compare.op1_register() != sum
      || looped.get(added + 2)?.mnemonic() != Mnemonic::Jb
   {
      return None;
   }
   let compared = counted + added + 1;
   let (held, stored) = if compare.op_kind(0) == OpKind::Register {
      let register = compare.op0_register();
      let at = (first..counted).rev().find(|&at| {
         let insn = &insns[at];
         insn.mnemonic() == Mnemonic::Mov
            && insn.op_kind(1) == OpKind::Register
            && insn.op1_register() == register
            && slot(insn, 0).is_some_and(|(base, _)| base == frame)
      })?;
      if insns[at..compared].iter().any(|insn| writes(insn, register)) {
         return None;
      }
      (slot(&insns[at], 0)?, at)
   } else {
      let held = slot(compare, 0)?;
      (held, (first..counted).rev().find(|&at| stores(&insns[at], held))?)
   };
   if held.0 != frame || insns[stored + 1..call].iter().any(|insn| stores(insn, held)) {
      return None;
   }
   let home = insns[..ENTRY_INSNS.min(insns.len())]
      .iter()
      .take_while(|insn| !writes(insn, spans))
      .find_map(|insn| {
         (insn.mnemonic() == Mnemonic::Mov
            && insn.op_kind(1) == OpKind::Register
            && insn.op1_register() == spans)
            .then(|| slot(insn, 0))
            .flatten()
      })?;
   let reloaded = insns[..counted]
      .iter()
      .rev()
      .find(|insn| writes(insn, model))
      .is_some_and(|insn| insn.mnemonic() == Mnemonic::Mov && slot(insn, 1) == Some(home));
   if home.0 != frame || !reloaded || insns.iter().filter(|insn| stores(insn, home)).count() != 1 {
      return None;
   }
   Some(((home.1 - span.1) as isize, (held.1 - span.1) as isize))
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
      run: None,
      rgb: pair,
   })
}

pub const LINKS_PTR: usize = 0x38;
pub const LINKS_LEN: usize = 0x40;
pub const LINK_BYTES: usize = 80;
pub const LINK_TAG: usize = 16;
pub const LINK_ID: usize = 24;
pub const USER_LINK: u32 = 6;
