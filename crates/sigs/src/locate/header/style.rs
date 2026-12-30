use iced_x86::{
   FlowControl,
   Instruction,
   Mnemonic,
   OpKind,
   Register,
};

use super::HeaderOfMessage;
use crate::{
   Found,
   index::{
      Body,
      CodeMap,
      Func,
      Line,
      Op,
      RegSet,
   },
   pick::Pick,
};

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct StyleForName {
   pub font:   NameFont,
   pub height: NameHeight,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct NameFont {
   pub set:   usize,
   pub style: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct NameHeight {
   pub set:   usize,
   pub scale: usize,
   pub value: f32,
}

pub fn color_for_name(ix: &CodeMap<'_>, header: &HeaderOfMessage) -> Found<Vec<usize>> {
   const REACH: usize = 0x100;
   let color = ix.isa.takes(3)?;
   let reads_tag = |func: &Func<'_>| {
      let mut steps = func.plain_steps();
      steps.truncate(REACH);
      let holds = RegSet::along(ix.isa, &steps, color);
      steps.iter().zip(holds).any(|(step, holds)| {
         let load = step.op.load().map(|(_, from)| from);
         let read = load.or_else(|| Some(step.op.compares().filter(|(_, value)| *value == 0)?.0));
         read.is_some_and(|from| {
            let is_tag = from.disp == 0 && matches!(from.size, 1 | 4);
            holds.has(from.base) && (is_tag || step.moved_base == Some((from.base, 4)))
         })
      })
   };
   let producers = ix.funcs(header.sites.iter().map(|site| site.make_name));
   let producers = producers.filter(reads_tag).starts();
   if producers.is_empty() {
      return Err("no producer of header names reads the tag of a color".to_owned());
   }
   Ok(producers)
}

pub fn style_for_name(ix: &CodeMap<'_>, header: &HeaderOfMessage) -> Found<StyleForName> {
   let mut funcs = header.builders();
   for builder in header.builders() {
      funcs.extend(ix.func(builder)?.calls());
   }
   let funcs = funcs.into_iter().settled().into_iter();
   funcs
      .filter_map(|func| dresses_name(ix, &ix.func(func).ok()?))
      .alike("name style")
}

fn dresses_name(ix: &CodeMap<'_>, func: &Func<'_>) -> Option<StyleForName> {
   const REACH: usize = 47;
   let body = func.flat_body();
   body.lines().find_map(|line| {
      let picked = Picked::before(ix, &body, line).or_else(|| Picked::by(ix, &body, line))?;
      let after = body.after(picked.at).take(REACH).collect::<Vec<_>>();
      let height = scale_by_call(ix, &after).or_else(|| scale_in_place(ix, &after))?;
      Some(StyleForName {
         font: picked.font,
         height,
      })
   })
}

struct Picked {
   at:   usize,
   font: NameFont,
}

fn style_behind(disp: isize) -> Option<u32> {
   const STYLES: u32 = 0x100;
   u32::try_from(disp).ok().filter(|&style| style < STYLES)
}

impl Picked {
   fn before(ix: &CodeMap<'_>, body: &Body, line: Line<'_>) -> Option<Self> {
      const REACH: usize = 11;
      let Op::Offset { reg, base, disp } = line.op() else {
         return None;
      };
      let style = style_behind(disp).filter(|_| reg == base && reg != ix.isa.sp())?;
      let dst = ix.isa.arg(1)?;
      let mut moved = reg == dst;
      for next in body.after(line.at).take(REACH) {
         moved |= next.op() == Op::Move { dst, src: reg };
         if let Some(set) = next.op().callee() {
            return moved.then_some(Self {
               at:   next.at,
               font: NameFont { set, style },
            });
         }
      }
      None
   }

   fn by(ix: &CodeMap<'_>, body: &Body, line: Line<'_>) -> Option<Self> {
      const PICKER: usize = 0x10;
      let set = line.op().callee()?;
      let made = body.call_behind(line.at, ix.isa.arg(1)?)?;
      let picker = ix.func(made.op().callee()?).ok();
      let picker = picker.filter(|func| func.size() <= PICKER)?;
      let style = picker.plain_steps().iter().find_map(|step| {
         match step.op {
            Op::Offset { reg, base, disp }
               if reg == ix.isa.ret() && Some(base) == ix.isa.arg(0) =>
            {
               style_behind(disp)
            },
            _ => None,
         }
      });
      let style = style.filter(|&style| style != 0)?;
      Some(Self {
         at:   line.at,
         font: NameFont { set, style },
      })
   }
}

fn text_height(ix: &CodeMap<'_>, line: &Line<'_>) -> Option<f32> {
   let Op::Global {
      target,
      store: false,
   } = line.op()
   else {
      return None;
   };
   ix.float(target)
      .filter(|height| (8.0..=64.0).contains(height))
}

fn scale_by_call(ix: &CodeMap<'_>, after: &[Line<'_>]) -> Option<NameHeight> {
   after.windows(2).enumerate().find_map(|(at, pair)| {
      let value = text_height(ix, &pair[0])?;
      let scale = pair[1].op().callee()?;
      let mut callees = after[at + 2..].iter().filter_map(|line| line.op().callee());
      let set = callees.next()?;
      Some(NameHeight { set, scale, value })
   })
}

fn scale_in_place(ix: &CodeMap<'_>, after: &[Line<'_>]) -> Option<NameHeight> {
   let calls = calls_within(after);
   calls.windows(4).find_map(|calls| {
      let &[flag, read, again, (_, set)] = calls else {
         return None;
      };
      let keys = scale_keys(ix, after, [flag, read, again])?;
      let value = after[read.0..again.0]
         .iter()
         .find_map(|line| text_height(ix, line))?;
      let callers = ix.func(flag.1).ok()?.plain_callers();
      let mut scales = callers
         .iter()
         .filter(|func| scales(ix, func, [flag.1, read.1, read.1], keys).unwrap_or(false));
      let scale = scales.next()?.start;
      Some(NameHeight { set, scale, value })
   })
}

fn calls_within(lines: &[Line<'_>]) -> Vec<(usize, usize)> {
   let calls = lines.iter().enumerate();
   let calls = calls.filter_map(|(at, line)| Some((at, line.op().callee()?)));
   calls.collect()
}

fn thread_local(ix: &CodeMap<'_>, getter: usize) -> Option<usize> {
   const LONGEST: usize = 0x10;
   let getter = ix.func(getter).ok()?;
   if getter.size() > LONGEST {
      return None;
   }
   let named = getter.plain_steps().into_iter();
   let (reg, slot) = named.filter_map(|step| step.op.address()).lone()?;
   (ix.isa.arg(0) == Some(reg)).then_some(slot)
}

fn scale_keys(
   ix: &CodeMap<'_>,
   lines: &[Line<'_>],
   [flag, read, again]: [(usize, usize); 3],
) -> Option<[usize; 2]> {
   let this = ix.isa.arg(0)?;
   let key = |from: usize, to: usize| {
      let mut addresses = lines[from..to]
         .iter()
         .rev()
         .filter_map(|line| line.op().address());
      let (_, slot) = addresses.find(|&(reg, _)| reg == this)?;
      let key = ix.image.one_word_from(slot)?;
      Some(thread_local(ix, key).unwrap_or(key))
   };
   let same = read.1 == again.1;
   same.then_some([key(flag.0, read.0)?, key(read.0, again.0)?])
}

fn scales(
   ix: &CodeMap<'_>,
   func: &Func<'_>,
   callees: [usize; 3],
   keys: [usize; 2],
) -> Option<bool> {
   const LONGEST: usize = 0x80;
   if func.size() > LONGEST || func.calls() != callees {
      return Some(false);
   }
   let body = func.flat_body();
   let lines = body.lines().collect::<Vec<_>>();
   let &[flag, read, again] = &calls_within(&lines)[..] else {
      return Some(false);
   };
   let code = body.steps.iter().map(|step| ix.x86(step));
   let code = code.collect::<Option<Vec<_>>>()?;
   let entry = &code[..flag.0];
   let kept = entry
      .iter()
      .find(|insn| insn.op1_kind() == OpKind::Register && insn.op1_register() == Register::XMM0)?;
   let is_kept = |insn: &Instruction, op: u32| {
      insn.op_kind(op) == kept.op0_kind()
         && if kept.op0_kind() == OpKind::Register {
            insn.op_register(op) == kept.op0_register()
         } else {
            insn.memory_base() == kept.memory_base()
               && insn.memory_displacement64() == kept.memory_displacement64()
         }
   };
   let is_product = |insn: &&Instruction| insn.mnemonic() == Mnemonic::Mulss;
   let stays_in_frame = |insn: &Instruction| {
      matches!(insn.mnemonic(), Mnemonic::Lea | Mnemonic::Call)
         || matches!(insn.memory_base(), Register::RSP | Register::RBP)
         || insn.op_kinds().all(|kind| kind != OpKind::Memory)
   };
   let mut between = code[read.0..again.0].iter().filter(is_product);
   Some(
      code.iter().filter(is_product).count() == 2
         && between.any(|insn| is_kept(insn, 0) || is_kept(insn, 1))
         && entry
            .iter()
            .all(|insn| insn.flow_control() == FlowControl::Next)
         && code.iter().all(stays_in_frame)
         && scale_keys(ix, &lines, [flag, read, again]) == Some(keys),
   )
}
