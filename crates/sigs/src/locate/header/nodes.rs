use iced_x86::{
   Mnemonic,
   OpKind,
};

use super::{
   MessageHeader,
   boxed_size,
};
use crate::{
   Found,
   index::{
      CodeMap,
      Func,
      Isa,
      Op,
      RegSet,
      Value,
      flow::Val,
   },
   pick::Pick,
};

const WORD: isize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct NodeLeaf {
   pub new:  usize,
   pub push: usize,
   pub size: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct NodeTooltip {
   pub id:      usize,
   pub tooltip: usize,
}

fn makes_text(ix: &CodeMap<'_>, header: &MessageHeader) -> Found<usize> {
   const HEAD: usize = 16;
   if !matches!(ix.isa, Isa::X86_64 { .. }) {
      return Err("images and tooltips of nodes are x86 only so far".to_owned());
   }
   let head = ix.func(header.svg.leaf.new)?.head(HEAD);
   let mut callees = head.iter().filter_map(|step| step.op.callee());
   callees
      .next()
      .ok_or_else(|| "node svg_new makes no text for its path".to_owned())
}

pub fn node_image(ix: &CodeMap<'_>, header: &MessageHeader) -> Found<NodeLeaf> {
   const REACH: usize = 31;
   const FEWEST: usize = 2;
   let text = makes_text(ix, header)?;
   let makers = ix.func(text)?.flat_callers();
   let makers = makers.filter(|func| func.start != header.svg.leaf.new);
   let (new, size) = makers
      .iter()
      .filter_map(|func| Some((func, image_size(ix, func, text)?)))
      .single("node image new")?;
   let mut pushes = Vec::new();
   for user in new.flat_callers().iter() {
      let body = user.flat_body();
      for (made, _) in body.calls().filter(|&(_, callee)| callee == new.start) {
         let after = body.after(made.at).take(REACH);
         let mut calls = after.filter_map(|line| Some((line, line.op().callee()?)));
         let push = calls.find(|&(line, callee)| {
            let on_stack = |arg: usize| matches!(line.arg(arg), Val::Stack(_));
            on_stack(1) && !on_stack(0) && boxes_leaf(ix, callee, size)
         });
         pushes.extend(push.map(|(_, callee)| callee));
      }
   }
   Ok(NodeLeaf {
      new: new.start,
      push: pushes.into_iter().leading("node image push", FEWEST)?,
      size,
   })
}

fn image_size(ix: &CodeMap<'_>, func: &Func<'_>, text: usize) -> Option<usize> {
   const LONGEST: usize = 0xC0;
   const LARGEST: usize = 0x100;
   const URL: isize = 0x18;
   const UNSET: Value = Value::Imm(0xFF);
   let this = ix.isa.arg(0)?;
   if func.size() > LONGEST {
      return None;
   }
   let steps = func.steps();
   let calls = steps.iter().enumerate();
   let calls = calls.filter_map(|(at, step)| Some((at, step.op.callee()?)));
   let (call, _) = calls.lone().filter(|&(_, callee)| callee == text)?;
   let (before, after) = steps.split_at(call);
   let kept = before.iter().find_map(|step| {
      match step.op {
         Op::Move { dst, src } if src == this && dst != this => Some(dst),
         _ => None,
      }
   })?;
   let url = before.iter().find_map(|step| {
      match step.op {
         Op::Offset { reg, base, disp } if [reg, base] == [this; 2] => Some(disp),
         _ => None,
      }
   })?;
   let stores = after.iter().filter_map(|step| step.op.store());
   let stores = stores.filter(|(_, into)| into.base == kept);
   let stores = stores.collect::<Vec<_>>();
   let unset = stores
      .iter()
      .any(|(value, into)| (*value, into.size) == (UNSET, 1));
   let floats = steps.iter().filter_map(|step| {
      let insn = ix.x86(step)?;
      let stores = insn.mnemonic() == Mnemonic::Movss && insn.op1_kind() == OpKind::Register;
      ix.changed(step).filter(|into| stores && into.base == kept)
   });
   let floats = floats.map(|into| into.disp).collect::<Vec<_>>();
   let width = *floats.iter().min()?;
   if floats.len() != 2 || !floats.contains(&(width + 4)) || width <= url {
      return None;
   }
   let ends = stores.iter().map(|(_, into)| into.next().disp);
   let end = ends.chain([url + URL, width + WORD]).max()?;
   let size = usize::try_from(end).ok()?.next_multiple_of(8);
   (unset && size <= LARGEST && (URL..LARGEST.cast_signed()).contains(&url)).then_some(size)
}

fn boxes_leaf(ix: &CodeMap<'_>, push: usize, size: usize) -> bool {
   const DEPTH: usize = 3;
   const LONGEST: usize = 0x400;
   const COUNTS: usize = 0x10;
   let boxed = Some((size + COUNTS) as u64);
   let mut level = vec![push];
   for _ in 0..DEPTH {
      let mut next = Vec::new();
      let funcs = level.iter().filter_map(|&start| ix.func(start).ok());
      for func in funcs.filter(|func| func.size() <= LONGEST) {
         let body = func.body();
         for (line, callee) in body.calls() {
            if boxed_size(&line) == boxed {
               return true;
            }
            next.push(callee);
         }
      }
      level = next.into_iter().settled();
   }
   false
}

pub fn node_tooltip(ix: &CodeMap<'_>, header: &MessageHeader) -> Found<NodeTooltip> {
   let text = makes_text(ix, header)?;
   let keys = ix.text(b"SUPPRESS_NOTIFICATIONS_TOOLTIP").into_iter();
   let users = keys.flat_map(|key| ix.flat_loaders(key..key + 1).starts());
   let users = ix.funcs(users);
   let callees = ix.funcs(users.iter().flat_map(Func::calls));
   let starts = |wanted: &dyn Fn(&Func<'_>) -> bool, what: &str| {
      let wanted = callees.iter().filter(|func| wanted(func));
      Ok::<_, String>(wanted.single(what)?.start)
   };
   Ok(NodeTooltip {
      id:      starts(&|func| sets_id(ix, func, text), "node set_id")?,
      tooltip: starts(&|func| sets_tooltip(ix, func), "node set_tooltip")?,
   })
}

fn sets_id(ix: &CodeMap<'_>, func: &Func<'_>, text: usize) -> bool {
   const HEAD: usize = 24;
   let (Some(id), Some(len)) = (ix.isa.arg(1), ix.isa.arg(2)) else {
      return false;
   };
   let mut steps = func.head(HEAD);
   let call = steps.iter().position(|step| step.op.callee().is_some());
   let Some(call) = call.filter(|&call| steps[call].op == Op::Call(text)) else {
      return false;
   };
   steps.truncate(call);
   let holds = RegSet::along(ix.isa, &steps, id);
   let loads = |reg: u8, disp: isize| {
      steps.iter().zip(&holds).any(|(step, holds)| {
         step
            .op
            .loads_word()
            .is_some_and(|(into, from)| into == reg && from.disp == disp && holds.has(from.base))
      })
   };
   loads(id, WORD) && loads(len, 2 * WORD)
}

fn sets_tooltip(ix: &CodeMap<'_>, func: &Func<'_>) -> bool {
   const LONGEST: usize = 0x40;
   const NONE: Val = Val::Imm(0);
   if func.size() > LONGEST {
      return false;
   }
   let body = func.body();
   let leaving = body.lines().filter(|line| {
      let target = line.op().goes_to();
      let within = matches!(line.op(), Op::Jump(target) if func.holds(target));
      target.is_some() && !within
   });
   let Some(call) = leaving.lone() else {
      return false;
   };
   let last = if ix.isa.arg_regs() > 4 {
      call.arg(4) == NONE
   } else {
      body.lines().take(call.at).any(|line| {
         line.op().store().is_some_and(|(value, into)| {
            (value, into.size) == (Value::Imm(0), 4) && line.on_stack(into).is_some()
         })
      })
   };
   last && call.arg(2) == NONE && call.arg(3) == NONE
}
