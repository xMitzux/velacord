use iced_x86::{
   InstructionInfoFactory,
   OpAccess,
};

use super::MessageHeader;
use crate::{
   Found,
   index::{
      Body,
      CodeMap,
      Func,
      Isa,
      Native,
      Op,
      Reg,
      RegSet,
      Step,
      Value,
      flow::{
         self,
         Val,
      },
   },
   locate::{
      rows::same_code,
      terms::gpr,
   },
   pick::Pick,
};

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct NodeText {
   pub make:  usize,
   pub tint:  usize,
   pub write: usize,
}

fn may_read(ix: &CodeMap<'_>, step: &Step, reg: Reg) -> bool {
   if matches!(step.native, Native::X86(_)) {
      let Some(insn) = ix.x86(step) else {
         return true;
      };
      let mut factory = InstructionInfoFactory::new();
      let mut used = factory.info(&insn).used_registers().iter();
      return used.any(|used| {
         let writes_only = matches!(
            used.access(),
            OpAccess::None | OpAccess::Write | OpAccess::CondWrite | OpAccess::NoMemAccess
         );
         !writes_only && gpr(used.register()) == Some(reg)
      });
   }
   let stored = step.op.stores().any(|(value, _)| value == Value::Reg(reg));
   stored
      || step.op.base() == Some(reg)
      || match step.op {
         Op::Move { src: read, .. }
         | Op::LoadAt { index: read, .. }
         | Op::Cmp { reg: read, .. } => read == reg,
         Op::Global { .. } | Op::VecGlobal { .. } | Op::Other => true,
         _ => false,
      }
}

pub fn takes_nothing(ix: &CodeMap<'_>, func: usize) -> bool {
   const HEAD: usize = 8;
   const ARGS: usize = 4;
   let args = (0..ARGS).filter_map(|index| ix.isa.arg(index));
   let args = args.collect::<Vec<_>>();
   let head = ix.func(func).map(|func| func.head(HEAD));
   for step in head.unwrap_or_default() {
      if flow::calls(&step) || matches!(step.op, Op::Jump(_) | Op::Ret) {
         return true;
      }
      if args.iter().any(|&arg| may_read(ix, &step, arg)) {
         return false;
      }
   }
   false
}

fn converts_color(ix: &CodeMap<'_>, func: usize, push_child: usize) -> bool {
   let isa = ix.isa;
   let (Ok(func), Some(this), Some(color)) = (ix.func(func), isa.arg(0), isa.arg(1)) else {
      return false;
   };
   let steps = func.flat_steps();
   let leaves = |step: &Step| matches!(step.op, Op::Jump(target) if !func.holds(target));
   let ends = |step: &Step| step.op == Op::Ret || leaves(step);
   let last = steps.iter().position(ends).unwrap_or(steps.len());
   let until = steps.iter().take(last.saturating_add(1)).enumerate();
   let calls = until.filter(|(_, step)| leaves(step) || matches!(step.op, Op::Call(_)));
   let calls = calls.map(|(at, _)| at).collect::<Vec<_>>();
   let body = Body::new(ix, steps);
   let [Some(convert), Some(set)] = [0, 1].map(|call| body.line(*calls.get(call)?)) else {
      return false;
   };
   if calls.len() > 2 || set.op().goes_to() == Some(push_child) {
      return false;
   }
   let holds = RegSet::along(isa, &body.steps, color);
   let given = if isa.sret() == this { color } else { this };
   let converted = convert.reg(isa.sret());
   holds[convert.at].has(given)
      && matches!(converted, Val::Stack(_))
      && set.arg(1) == converted
      && !matches!(set.arg(2), Val::Addr(_))
}

fn passed_kind(body: &Body, push_child: usize) -> Option<usize> {
   let mut pushes = body
      .lines()
      .filter(|line| line.op().goes_to() == Some(push_child));
   pushes.find_map(|line| {
      match line.arg(2) {
         Val::Addr(kind) => Some(kind),
         _ => None,
      }
   })
}

fn text_push(ix: &CodeMap<'_>, child_node: usize) -> Found<(usize, usize)> {
   const HEAD: usize = 24;
   const TEXT: Option<u64> = Some(1);
   let head = |func: &Func<'_>| {
      let mut steps = func.flat_steps();
      steps.truncate(HEAD);
      Body::new(ix, steps)
   };
   let child_node = ix.func(child_node)?;
   let push_child = child_node.call(0)?;
   let Some(child_kind) = passed_kind(&head(&child_node), push_child.start) else {
      return inlined_text_push(ix, &child_node);
   };
   let tags_text = |body: &Body| {
      body.lines().any(|line| {
         line.op().store().is_some_and(|(value, into)| {
            (into.disp, into.size) == (0, 4)
               && line.number(value) == TEXT
               && line.on_stack(into).is_some()
         })
      })
   };
   let callers = push_child.flat_callers();
   let texts = callers.iter().filter_map(|func| {
      let body = head(func);
      let kind = passed_kind(&body, push_child.start).filter(|_| tags_text(&body))?;
      let alike = kind == child_kind || same_kind(ix, kind, child_kind);
      alike.then_some((kind == child_kind, func))
   });
   let (own, copies) = texts.partition::<Vec<_>, _>(|(own, _)| *own);
   let what = "node push_text";
   if !own.is_empty() {
      let (_, push) = own.into_iter().single(what)?;
      return Ok((push_child.start, push.start));
   }
   let sizes = copies.iter().map(|(_, func)| func.size());
   sizes.alike(what)?;
   Ok((push_child.start, copies[0].1.start))
}

fn same_kind(ix: &CodeMap<'_>, first: usize, second: usize) -> bool {
   if ix.isa != Isa::Aarch64 {
      return same_code(ix, first, second);
   }
   let calls = [first, second].map(|kind| {
      let steps = ix.func(kind).ok()?.until_ret()?;
      let callees = steps.iter().filter_map(|step| step.op.callee());
      Some(callees.collect::<Vec<_>>())
   });
   calls[0].as_ref().is_some_and(|calls| !calls.is_empty()) && calls[0] == calls[1]
}

#[derive(PartialEq, Eq)]
struct LeafPush {
   unique:   usize,
   children: usize,
   tag:      u64,
}

impl LeafPush {
   fn of(ix: &CodeMap<'_>, func: &Func<'_>) -> Option<Self> {
      const LONGEST: usize = 0x180;
      let steps = func.until_ret().filter(|_| func.size() <= LONGEST)?;
      let body = Body::new(ix, steps);
      let calls = body.calls().collect::<Vec<_>>();
      let [(_, unique), (push, children)] = calls[..] else {
         return None;
      };
      let leaf = push.arg(1).stack()?;
      let mut tags = body.lines().take(push.at).rev().filter_map(|line| {
         let (value, into) = ix.stored(line.step)?;
         let is_tag = into.size == 4 && line.on_stack(into) == Some(leaf);
         line.number(value).filter(|_| is_tag)
      });
      Some(Self {
         unique,
         children,
         tag: tags.next()?,
      })
   }
}

fn inlined_text_push(ix: &CodeMap<'_>, child_node: &Func<'_>) -> Found<(usize, usize)> {
   const CHILD: u64 = 0;
   const TEXT: u64 = 1;
   let child = LeafPush::of(ix, child_node).filter(|push| push.tag == CHILD);
   let wanted = child.map(|push| LeafPush { tag: TEXT, ..push });
   let wanted = wanted.ok_or("child_node passes no node kind")?;
   let callers = ix.func(wanted.children)?.flat_callers();
   let pushes = callers.filter(|func| LeafPush::of(ix, func).as_ref() == Some(&wanted));
   let shape = |func: &Func<'_>| {
      if ix.isa == Isa::Aarch64 {
         return Some((func.size(), Vec::new()));
      }
      let steps = func.until_ret()?;
      let mnemonics = steps
         .iter()
         .map(|step| ix.x86(step).map(|insn| insn.mnemonic()));
      Some((0, mnemonics.collect::<Vec<_>>()))
   };
   pushes.iter().map(shape).alike("node push_text")?;
   let nearest = pushes
      .iter()
      .map(|func| (func.start.abs_diff(child_node.start), func.start))
      .min();
   let (_, push) = nearest.ok_or("no node push_text")?;
   Ok((wanted.children, push))
}

pub fn node_text(ix: &CodeMap<'_>, header: &MessageHeader) -> Found<NodeText> {
   const FEWEST: usize = 2;
   let isa = ix.isa;
   let node = isa.takes(0)?;
   let (push_child, push) = text_push(ix, header.add_child)?;
   let mut opens = Vec::new();
   let mut converters = Vec::new();
   for builder in header.builders() {
      let steps = ix.func(builder)?.flat_steps();
      let mut converts = Vec::new();
      for (at, step) in steps.iter().enumerate() {
         let Some(callee) = step.op.callee() else {
            continue;
         };
         let after = &steps[at + 1..];
         let next = after.iter().position(flow::calls);
         let given = next.is_some_and(|next| {
            let holds = RegSet::along(isa, &after[..=next], isa.ret());
            holds[next].has(node)
         });
         if given && takes_nothing(ix, callee) {
            opens.push(callee);
         }
         if converts_color(ix, callee, push_child) {
            converts.push(callee);
         }
      }
      converters.push(converts.into_iter().settled());
   }
   let everywhere = |callee: &usize| converters.iter().all(|callees| callees.contains(callee));
   let colors = converters.iter().flatten().copied().filter(everywhere);
   Ok(NodeText {
      make:  opens.into_iter().leading("node_new", FEWEST)?,
      tint:  colors.agreed("node text_color")?,
      write: push,
   })
}
