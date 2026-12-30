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
      CodeMap,
      Func,
      FuncList,
      Isa,
      Native,
      Op,
      Step,
   },
   only,
};

#[derive(
   Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub struct GroupOfMember {
   pub header: usize,
   pub theme:  usize,
   pub slot:   isize,
}

pub fn group_of_member(ix: &CodeMap<'_>, colors: usize) -> Found<GroupOfMember> {
   if ix.isa == Isa::Aarch64 {
      return Err("this isn't looked up on arm64 so far".to_owned());
   }
   let label = ix.literal(b"CHANNEL_MEMBERS_A11Y_LABEL");
   let plural = ix.literal(b"{title}, {count, plural");
   let Some(getter) = ix.function(colors).and_then(|func| {
      func.steps().iter().find_map(|step| {
         match step.op {
            Op::Call(target) => Some(target),
            _ => None,
         }
      })
   }) else {
      return Err("theme getter not found".to_owned());
   };
   let mut found = Vec::new();
   for func in label
      .iter()
      .filter(|func| plural.iter().any(|other| other.start == func.start))
   {
      let steps = func.steps();
      let Some(theme) = steps.iter().find_map(|step| {
         match step.op {
            Op::Call(target) => Some(target),
            _ => None,
         }
      }) else {
         continue;
      };
      if theme != getter {
         continue;
      }
      let slot = steps.iter().find_map(|step| {
         match step.op {
            Op::Load { size: 4, disp, .. } if (0x100..0x2000).contains(&disp) => Some(disp),
            _ => None,
         }
      });
      if let Some(slot) = slot {
         found.push(GroupOfMember {
            header: func.start,
            theme,
            slot,
         });
      }
   }
   found.sort();
   found.dedup();
   only(found, "header of a group in the member list")
}

#[derive(
   Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub struct MentionAvatar {
   pub extras:  usize,
   pub inline:  usize,
   pub source:  usize,
   pub scale:   PictureScale,
   pub convert: TextCopy,
   pub item:    usize,
   pub tail:    usize,
}

#[derive(
   Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub enum PictureScale {
   Whole(usize),
   Parts {
      fixed:  usize,
      read:   usize,
      screen: usize,
      zoom:   usize,
   },
}

#[derive(
   Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub enum TextCopy {
   Owned(usize),
   Borrowed(usize),
}

pub const ITEM_BYTES: usize = 152;
pub const ITEM_TAIL: usize = 0x50;
pub const MOST_ITEM_BYTES: usize = 0x100;
pub const MOST_AVATAR_COPIES: usize = 16;
const TAIL_TAG: u64 = 0x18;

pub fn mention_avatar(ix: &CodeMap<'_>) -> Found<Vec<MentionAvatar>> {
   if ix.isa == Isa::Aarch64 {
      return Err("this isn't looked up on arm64 so far".to_owned());
   }
   let mut found = Vec::new();
   let icons = ix.text(b"mention-guild-icon");
   for func in ix.literal(b"mention-guild-icon").iter() {
      let steps = func.steps();
      let mut calls = Vec::new();
      for (at, step) in steps.iter().enumerate() {
         if let Op::Call(target) = step.op {
            calls.push((at, target));
         }
      }
      let Some((source, scale)) =
         calls
            .iter()
            .enumerate()
            .skip(1)
            .find_map(|(n, &(at, target))| {
               steps[at.saturating_sub(3)..at]
                  .iter()
                  .any(|step| matches!(step.op, Op::Imm { value: 6, .. }))
                  .then(|| Some((target, picture_scale(&steps, &calls[..n])?)))
                  .flatten()
            })
      else {
         continue;
      };
      let Some(convert) = ix.function(source).and_then(|func| text_copy(&func)) else {
         continue;
      };
      let mut inline = calls
         .iter()
         .filter_map(|&(_, target)| {
            let callee = ix
               .function(target)
               .filter(|callee| callee.start == target)?;
            Some((target, item_size(ix, &callee)?))
         })
         .collect::<Vec<_>>();
      crate::distinct(&mut inline);
      if let [(inline, item)] = inline[..]
         && let Some(tail) = item_tail(ix, &steps, inline, &icons)
         && item.checked_sub(tail) == Some(ITEM_BYTES - ITEM_TAIL)
      {
         found.push(MentionAvatar {
            extras: func.start,
            inline,
            source,
            scale,
            convert,
            item,
            tail,
         });
      }
   }
   found.sort();
   found.dedup();
   if found.is_empty() || found.len() > MOST_AVATAR_COPIES {
      return Err(format!("mention extras fit {} times", found.len()));
   }
   Ok(found)
}

fn item_tail(ix: &CodeMap<'_>, steps: &[Step], inline: usize, icons: &[usize]) -> Option<usize> {
   let named = steps
      .iter()
      .position(|step| matches!(step.op, Op::Addr { target, .. } if icons.contains(&target)))?;
   let (base, tag) = steps[..named].iter().rev().take(3).find_map(|step| {
      match step.op {
         Op::Store {
            value: crate::index::Value::Imm(TAIL_TAG),
            base,
            disp,
            size: 1,
         } => Some((base, disp)),
         _ => None,
      }
   })?;
   let call = named
      + steps[named..]
         .iter()
         .position(|step| step.op == Op::Call(inline))?;
   let item_reg = ix.isa.arg(2)?;
   let start = steps[named..call].iter().rev().find_map(|step| {
      match step.op {
         Op::Offset {
            reg,
            base: from,
            disp,
         } if reg == item_reg && from == base => Some(disp),
         _ => None,
      }
   })?;
   usize::try_from(tag - start).ok()
}

const CALLS_BETWEEN_READS: usize = 2;

fn picture_scale(steps: &[Step], calls: &[(usize, usize)]) -> Option<PictureScale> {
   let key_before = |at: usize| {
      steps[at.saturating_sub(2)..at].iter().find_map(|step| {
         match step.op {
            Op::Addr { target, .. } => Some(target),
            _ => None,
         }
      })
   };
   if let [earlier @ .., (second, read)] = calls
      && let Some(at) = earlier.iter().rposition(|(_, target)| target == read)
      && earlier.len() - at <= CALLS_BETWEEN_READS
      && let Some(&(_, fixed)) = at.checked_sub(1).and_then(|at| earlier.get(at))
      && let (Some(screen), Some(zoom)) = (key_before(earlier[at].0), key_before(*second))
   {
      return Some(PictureScale::Parts {
         fixed,
         read: *read,
         screen,
         zoom,
      });
   }
   calls.last().map(|&(_, scale)| PictureScale::Whole(scale))
}

fn text_copy(func: &Func<'_>) -> Option<TextCopy> {
   const LENGTH: (isize, u8) = (0x10, 8);
   let mut takes_length = false;
   for Step { op, .. } in func.steps() {
      match op {
         Op::Call(target) if takes_length => return Some(TextCopy::Borrowed(target)),
         Op::Call(target) => return Some(TextCopy::Owned(target)),
         Op::Load { disp, size, .. } => takes_length |= (disp, size) == LENGTH,
         _ => {},
      }
   }
   None
}

const COPIES_ITEM: usize = 3;

fn item_size(ix: &CodeMap<'_>, func: &Func<'_>) -> Option<usize> {
   let code = ix.image.read(func.start, func.size())?;
   let mut sizes = Decoder::with_ip(64, code, func.start as u64, DecoderOptions::NONE)
      .into_iter()
      .filter(|insn| insn.mnemonic() == Mnemonic::Imul && insn.op_count() == 3)
      .filter_map(|insn| usize::try_from(insn.immediate(2)).ok())
      .filter(|size| (ITEM_BYTES..=MOST_ITEM_BYTES).contains(size) && size.is_multiple_of(8))
      .collect::<Vec<_>>();
   crate::distinct(&mut sizes);
   match sizes[..] {
      [size] if is_inline(func, size) => Some(size),
      _ => None,
   }
}

fn is_inline(func: &Func<'_>, item: usize) -> bool {
   let steps = func.steps();
   let through_imports = steps
      .iter()
      .filter(|step| {
         step.op == Op::Other && matches!(step.native, Native::X86(iced_x86::Mnemonic::Call))
      })
      .count();
   let moves = through_imports >= COPIES_ITEM
      || steps
         .iter()
         .any(|step| matches!(step.native, Native::X86(iced_x86::Mnemonic::Movsb)))
      || func
         .calls()
         .iter()
         .any(|target| func.calls().iter().filter(|other| *other == target).count() >= COPIES_ITEM);
   steps.len() <= 160
      && moves
      && steps
         .iter()
         .any(|step| matches!(step.native, Native::X86(iced_x86::Mnemonic::Imul)))
      && steps
         .iter()
         .any(|step| matches!(step.op, Op::Imm { value, .. } if value == item as u64))
}

#[derive(
   Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub struct MentionInComposer {
   pub user:   Option<usize>,
   pub colors: usize,
}

pub fn mention_in_composer(ix: &CodeMap<'_>) -> Found<MentionInComposer> {
   if ix.isa == Isa::Aarch64 {
      return Err("this isn't looked up on arm64 so far".to_owned());
   }
   let user = ix.literal(b"text-area-user-mention");
   let role = ix.literal(b"text-area-role-mention");
   let mut found = Vec::new();
   for func in user
      .iter()
      .filter(|func| !role.iter().any(|other| other.start == func.start))
   {
      let shared = func
         .calls()
         .into_iter()
         .filter(|target| role.iter().any(|other| other.calls().contains(target)))
         .filter(|&target| {
            ix.function(target)
               .is_some_and(|callee| callee.start == target && is_pair(&callee))
         })
         .collect::<Vec<_>>();
      if let [colors] = shared[..] {
         found.push(MentionInComposer {
            user: Some(func.start),
            colors,
         });
      }
   }
   if found.is_empty() {
      found = shared_colors(ix, &user, &role)
         .into_iter()
         .map(|colors| MentionInComposer { user: None, colors })
         .collect();
   }
   only(found, "mentioning a user in the message box")
}

fn shared_colors(ix: &CodeMap<'_>, user: &FuncList<'_>, role: &FuncList<'_>) -> Vec<usize> {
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
      .filter(|&target| {
         ix.function(target)
            .is_some_and(|callee| callee.start == target && is_pair(&callee))
      })
      .collect::<Vec<_>>();
   crate::distinct(&mut found);
   found
}

#[derive(
   Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub struct MentionColor {
   pub func:     usize,
   pub kind:     isize,
   pub color:    isize,
   pub span_at:  Option<usize>,
   #[serde(default)]
   pub run:      Option<TextRun>,
   pub rgb:      usize,
   #[serde(default)]
   pub gradient: Option<RoleGradient>,
}

#[derive(
   Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub struct RoleGradient {
   pub func:   usize,
   pub role:   u32,
   pub colors: isize,
}

pub const ROLE_COLORS_LEN: usize = 12;
pub const MOST_ROLE_COLORS: usize = 3;

#[derive(
   Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub struct TextRun {
   pub style: usize,
   pub model: isize,
   pub start: isize,
   pub fill:  Option<isize>,
}

pub fn mention_color(ix: &CodeMap<'_>) -> Found<MentionColor> {
   if ix.isa == Isa::Aarch64 {
      return Err("this isn't looked up on arm64 so far".to_owned());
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
   crate::distinct(&mut span_at);
   let span_at = match span_at[..] {
      [] => None,
      [span_at] => Some(span_at),
      _ => return Err(format!("span style lookup fits {} times", span_at.len())),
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
   let mut found = only(found, "color of the text in a mention")?;
   if found.span_at.is_none() {
      found.run = text_run(ix, &trees, found.func).ok();
   }
   if let Some(run) = found.run {
      found.gradient = role_gradient(ix, &trees, found.kind, run.style).ok();
   }
   Ok(found)
}

const GRADIENT_STEPS: usize = 60;

fn role_gradient(
   ix: &CodeMap<'_>,
   trees: &FuncList<'_>,
   kind: isize,
   style: usize,
) -> Found<RoleGradient> {
   let span = ix
      .isa
      .arg(2)
      .ok_or("the third argument is out of reach here")?;
   let mut found = Vec::new();
   for tree in trees.iter() {
      let steps = tree.steps();
      let Some(styled) = steps
         .iter()
         .find(|step| step.op == Op::Call(style))
         .map(|step| step.at)
      else {
         continue;
      };
      let Some(insns) = decoded(ix, tree.start, tree.end) else {
         continue;
      };
      let Some(held) = arg_slot(ix, &insns, styled, 1) else {
         continue;
      };
      let mut targets = tree.calls();
      crate::distinct(&mut targets);
      for target in targets {
         let Some((role, colors)) = ix
            .function(target)
            .filter(|func| func.start == target)
            .and_then(|func| colors_of_roles(ix, &func, span, kind))
         else {
            continue;
         };
         let calls = steps
            .iter()
            .filter(|step| step.op == Op::Call(target))
            .map(|step| step.at)
            .collect::<Vec<_>>();
         if let [call] = calls[..]
            && arg_slot(ix, &insns, call, 2) == Some(held)
         {
            crate::locate::check_entry_for_hook(ix, target)?;
            found.push(RoleGradient {
               func: target,
               role,
               colors,
            });
         }
      }
   }
   crate::distinct(&mut found);
   only(found, "role mention gradient")
}

fn colors_of_roles(
   ix: &CodeMap<'_>,
   func: &Func<'_>,
   span: u8,
   kind: isize,
) -> Option<(u32, isize)> {
   let steps = func.steps();
   if steps.len() > GRADIENT_STEPS {
      return None;
   }
   let tagged = steps.windows(2).position(|pair| {
      matches!(
         (pair[0].op, pair[1].op),
         (Op::Load { reg, base, disp, size: 4 }, Op::Cmp { reg: cmp, value })
            if base == span && disp == kind && reg == cmp && (value == 0xFFFF_FFFF || value == u64::MAX)
      )
   })?;
   let role = steps[tagged + 2..].iter().find_map(|step| {
      match step.op {
         Op::Cmp { value, .. } if value < 0x100 => u32::try_from(value).ok(),
         _ => None,
      }
   })?;
   let colors = kind + 4;
   let from = (Register::RAX + u32::from(span), colors as i64);
   let copied = decoded(ix, func.start, func.end)?.iter().any(|insn| {
      insn.mnemonic() == Mnemonic::Movups && insn.op_count() == 2 && slot(insn, 1) == Some(from)
   });
   let empty = steps.iter().any(|step| {
      matches!(step.op, Op::Store {
         value: crate::index::Value::Imm(u64::MAX),
         disp: 0,
         size: 8,
         ..
      })
   });
   (copied && empty).then_some((role, colors))
}

fn decoded(ix: &CodeMap<'_>, start: usize, end: usize) -> Option<Vec<Instruction>> {
   let code = ix.image.read(start, end.checked_sub(start)?)?;
   Some(
      Decoder::with_ip(64, code, start as u64, DecoderOptions::NONE)
         .into_iter()
         .collect(),
   )
}

fn arg_slot(
   ix: &CodeMap<'_>,
   insns: &[Instruction],
   call: usize,
   arg: usize,
) -> Option<(Register, i64)> {
   let reg = Register::RAX + u32::from(ix.isa.arg(arg)?);
   let call = insns.iter().position(|insn| insn.ip() == call as u64)?;
   insns[call.saturating_sub(ARG_INSNS)..call]
      .iter()
      .rev()
      .find(|insn| writes(insn, reg))
      .filter(|insn| insn.mnemonic() == Mnemonic::Lea)
      .and_then(|insn| slot(insn, 1))
}

const SPAN_BYTES: u64 = 0x68;
const SPANS: i64 = 0x20;
const SPANS_LEN: i64 = 0x28;
const LOOP_INSNS: usize = 90;
const ARG_INSNS: usize = 12;
const ENTRY_INSNS: usize = 60;

fn text_run(ix: &CodeMap<'_>, trees: &FuncList<'_>, color: usize) -> Found<TextRun> {
   let mut found = Vec::new();
   for tree in trees.iter() {
      let mut styles = tree.calls();
      crate::distinct(&mut styles);
      styles.retain(|&style| {
         ix.function(style).is_some_and(|func| {
            func.start == style
               && func.calls().contains(&color)
               && func
                  .callers()
                  .iter()
                  .all(|caller| caller.start == tree.start)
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
            crate::locate::check_entry_for_hook(ix, style)?;
            let fill = ix.function(style).and_then(|func| run_fill(ix, &func));
            found.push(TextRun {
               style,
               model,
               start,
               fill,
            });
         }
      }
   }
   only(found, "mention text run")
}

const OPTIONAL_COLOR: i64 = 0x14;
const FILL_INSNS: usize = 4;

fn run_fill(ix: &CodeMap<'_>, func: &Func<'_>) -> Option<isize> {
   let insns = decoded(ix, func.start, func.end)?;
   let present = |at: usize| {
      let insn = &insns[at];
      let place = (insn.mnemonic() == Mnemonic::Mov && insn.memory_size().size() == 4)
         .then(|| slot(insn, 0))
         .flatten()?;
      let one = if insn.op_kind(1) == OpKind::Register {
         let from = insn.op1_register().full_register();
         let set = insns[..at].iter().rev().find(|insn| writes(insn, from))?;
         set.mnemonic() == Mnemonic::Mov
            && set.op_kind(1) == OpKind::Immediate32
            && set.immediate32() == 1
      } else {
         insn.op_kind(1) == OpKind::Immediate32 && insn.immediate32() == 1
      };
      one.then_some(place)
   };
   let mut found = Vec::new();
   for at in 0..insns.len() {
      let Some((base, color)) = present(at) else {
         continue;
      };
      found.extend(
         (at + 1..insns.len().min(at + 1 + FILL_INSNS))
            .filter_map(present)
            .filter(|&(other, fill)| other == base && fill == color + OPTIONAL_COLOR)
            .map(|(_, fill)| fill as isize),
      );
   }
   crate::distinct(&mut found);
   match found[..] {
      [fill] if (0..0x100).contains(&fill) => Some(fill),
      _ => None,
   }
}

fn slot(insn: &Instruction, operand: u32) -> Option<(Register, i64)> {
   (insn.op_kind(operand) == OpKind::Memory
      && insn.memory_index() == Register::None
      && insn.memory_base().is_gpr64())
   .then(|| {
      (
         insn.memory_base(),
         insn.memory_displacement64().cast_signed(),
      )
   })
}

fn writes(insn: &Instruction, register: Register) -> bool {
   insn.op_count() > 0
      && insn.op_kind(0) == OpKind::Register
      && insn.op0_register().full_register() == register
      && !matches!(
         insn.mnemonic(),
         Mnemonic::Cmp | Mnemonic::Test | Mnemonic::Push
      )
}

fn stores(insn: &Instruction, at: (Register, i64)) -> bool {
   let Some((base, disp)) = insn.op_count().gt(&0).then(|| slot(insn, 0)).flatten() else {
      return false;
   };
   let size = insn.memory_size().size().max(1) as i64;
   base == at.0
      && disp < at.1 + 8
      && at.1 < disp + size
      && !matches!(
         insn.mnemonic(),
         Mnemonic::Cmp | Mnemonic::Test | Mnemonic::Push | Mnemonic::Call | Mnemonic::Jmp
      )
}

fn run_slots(ix: &CodeMap<'_>, start: usize, end: usize, call: usize) -> Option<(isize, isize)> {
   let spans = Register::RAX + u32::from(ix.isa.arg(1)?);
   let insns = decoded(ix, start, end)?;
   let span = arg_slot(ix, &insns, call, 1)?;
   let call = insns.iter().position(|insn| insn.ip() == call as u64)?;
   let frame = span.0;
   let first = call.saturating_sub(LOOP_INSNS);
   let (counted, model) = (first..call).rev().find_map(|at| {
      let insn = &insns[at];
      let (base, disp) = slot(insn, 1).filter(|_| insn.mnemonic() == Mnemonic::Mov)?;
      (disp == SPANS_LEN && base != frame).then_some((at, base))
   })?;
   let looped = &insns[counted..call];
   let strided = looped.iter().any(|insn| {
      insn.mnemonic() == Mnemonic::Imul && insn.op_count() == 3 && insn.immediate(2) == SPAN_BYTES
   });
   let listed = looped
      .iter()
      .any(|insn| insn.mnemonic() == Mnemonic::Mov && slot(insn, 1) == Some((model, SPANS)));
   let copied = looped.iter().any(|insn| {
      insn.mnemonic() == Mnemonic::Lea
         && insn.op0_register() == Register::RDI
         && slot(insn, 1) == Some(span)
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
   let compare = looped
      .get(added + 1)
      .filter(|insn| insn.mnemonic() == Mnemonic::Cmp)?;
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
      if insns[at..compared]
         .iter()
         .any(|insn| writes(insn, register))
      {
         return None;
      }
      (slot(&insns[at], 0)?, at)
   } else {
      let held = slot(compare, 0)?;
      (
         held,
         (first..counted)
            .rev()
            .find(|&at| stores(&insns[at], held))?,
      )
   };
   if held.0 != frame
      || insns[stored + 1..call]
         .iter()
         .any(|insn| stores(insn, held))
   {
      return None;
   }
   let home = spilled(&insns[..ENTRY_INSNS.min(insns.len())], spans)?;
   let reloaded = insns[..counted]
      .iter()
      .rev()
      .find(|insn| writes(insn, model))
      .is_some_and(|insn| insn.mnemonic() == Mnemonic::Mov && slot(insn, 1) == Some(home));
   if home.0 != frame
      || !reloaded
      || insns[..call]
         .iter()
         .filter(|insn| stores(insn, home))
         .count()
         != 1
   {
      return None;
   }
   Some(((home.1 - span.1) as isize, (held.1 - span.1) as isize))
}

fn spilled(insns: &[Instruction], arg: Register) -> Option<(Register, i64)> {
   let mut held = vec![arg];
   for insn in insns {
      let from = (insn.mnemonic() == Mnemonic::Mov && insn.op_kind(1) == OpKind::Register)
         .then(|| insn.op1_register().full_register())
         .filter(|from| held.contains(from));
      if from.is_some()
         && let Some(at) = slot(insn, 0)
      {
         return Some(at);
      }
      held.retain(|&reg| !writes(insn, reg));
      if from.is_some() && insn.op_kind(0) == OpKind::Register {
         held.push(insn.op0_register().full_register());
      }
      if held.is_empty() {
         return None;
      }
   }
   None
}

fn is_pair(func: &Func<'_>) -> bool {
   let calls = func.calls();
   calls.len() == 3 && calls[1] == calls[2] && calls[0] != calls[1] && func.steps().len() <= 40
}

fn is_span_at(func: &Func<'_>) -> bool {
   let steps = func.steps();
   steps.len() <= 40
      && steps
         .iter()
         .any(|step| matches!(step.native, Native::X86(iced_x86::Mnemonic::Movsb)))
      && steps
         .iter()
         .any(|step| matches!(step.native, Native::X86(iced_x86::Mnemonic::Imul)))
}

fn shape(func: &Func<'_>, span_at: Option<usize>) -> Option<MentionColor> {
   let steps = func.steps();
   if steps.len() > 160 {
      return None;
   }
   let kind = steps.windows(2).find_map(|pair| {
      match (pair[0].op, pair[1].op) {
         (
            Op::Load {
               reg, disp, size: 4, ..
            },
            Op::Cmp { reg: cmp, value },
         ) if reg == cmp && (value == 0xFFFF_FFFF || value == u64::MAX) => Some(disp),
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
               Op::Load { disp, size: 4, .. } if disp > kind => Some(disp),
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
      gradient: None,
   })
}

pub const LINKS_PTR: usize = 0x38;
pub const LINKS_LEN: usize = 0x40;
pub const LINK_BYTES: usize = 80;
pub const LINK_TAG: usize = 16;
pub const LINK_ID: usize = 24;
pub const LINK_TO_PERSON: u32 = 6;
