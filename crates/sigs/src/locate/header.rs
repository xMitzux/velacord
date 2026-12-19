use phoenix_hook::arm64::Insn;

use crate::{
   Found,
   index::{
      Func,
      Index,
      Isa,
      Native,
      Op,
      Reg,
      Step,
      Value,
      flow::{
         self,
         Regs,
         Val,
      },
   },
   locate::{
      clears,
      regs_of,
      rows,
   },
   one,
   only,
};

const HEADER_APP_TAG: &[u8] = b"\x0fheader-app-tag-\xc0\x00";
pub const MAX_HEADER_BUILDERS: usize = 3;
const NODE_SVG: &[u8] = b"features_ui/partner.svg";
const ROW_AVATAR: &[u8] = b"compact-avatar";
const ID_REACH: usize = 8;
const PUSH_REACH: usize = 24;

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct MessageHeader {
   pub sites:      Vec<HeaderSite>,
   #[serde(default)]
   pub badges:     Option<Badges>,
   pub child_node: usize,
   pub svg:        NodeSvg,
}

impl MessageHeader {
   #[must_use]
   pub fn shared_producer(&self) -> Option<usize> {
      let users = |producer: usize| {
         self
            .sites
            .iter()
            .filter(|site| site.producer == producer)
            .count()
      };
      self
         .sites
         .iter()
         .map(|site| site.producer)
         .max_by_key(|&producer| users(producer))
   }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct HeaderSite {
   pub site:     usize,
   pub builder:  usize,
   pub producer: usize,
   pub slot:     usize,
   #[serde(default)]
   pub extras:   Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub struct Badges {
   pub func: usize,
   pub tag:  usize,
   pub icon: usize,
   pub size: usize,
}

fn badges(ix: &Index<'_>, builders: &[usize], child_node: usize) -> Option<Badges> {
   let mut callers = builders
      .iter()
      .filter_map(|&builder| ix.func(builder).ok())
      .flat_map(|func| func.flat_callers().iter().map(|caller| caller.start).collect::<Vec<_>>())
      .collect::<Vec<_>>();
   callers.sort_unstable();
   callers.dedup();
   if callers.is_empty() {
      return row_badges(ix, child_node);
   }
   let mut callees = ix
      .func(*callers.first()?)
      .ok()?
      .flat_steps()
      .iter()
      .filter_map(|step| match step.op {
         Op::Call(callee) => Some(callee),
         _ => None,
      })
      .collect::<Vec<_>>();
   callees.sort_unstable();
   callees.dedup();
   let found = callees
      .into_iter()
      .filter_map(|callee| {
         let func = ix.func(callee).ok()?;
         let mut from = func.flat_callers().iter().map(|caller| caller.start).collect::<Vec<_>>();
         from.sort_unstable();
         from.dedup();
         (from == callers).then(|| badge_fields(ix, callee, &func.flat_steps(), child_node))?
      })
      .collect::<Vec<_>>();
   only(found, "header badges").ok()
}

fn row_badges(ix: &Index<'_>, child_node: usize) -> Option<Badges> {
   let rows = ix.literal(ROW_AVATAR).iter().map(|func| func.start).collect::<Vec<_>>();
   let found = ix
      .func(child_node)
      .ok()?
      .flat_callers()
      .iter()
      .filter(|func| func.flat_callers().iter().any(|caller| rows.contains(&caller.start)))
      .filter_map(|func| badge_fields(ix, func.start, &func.flat_steps(), child_node))
      .collect::<Vec<_>>();
   only(found, "header badges").ok()
}

fn badge_fields(ix: &Index<'_>, func: usize, steps: &[Step], child_node: usize) -> Option<Badges> {
   const WORD: isize = 8;
   let item = ix.isa.arg(0)?;
   if !steps.iter().any(|step| matches!(step.op, Op::Call(to) | Op::Jump(to) if to == child_node)) {
      return None;
   }
   let kept = steps.iter().find_map(|step| match step.op {
      Op::Move { dst, src } if src == item => Some(dst),
      _ => None,
   })?;
   let mut offsets = Vec::new();
   for (at, step) in steps.iter().enumerate() {
      let first = !steps[..at].iter().any(flow::calls);
      if let Op::Load { base, offset, size: 8, .. } = step.op
         && (base == kept || base == item && first)
         && offset > 0
         && !offsets.contains(&offset)
      {
         offsets.push(offset);
      }
   }
   let tag = *offsets.first()?;
   let icon = tag + 2 * WORD;
   (offsets.len() == 4 && offsets.contains(&(tag + WORD)) && offsets.contains(&icon) && offsets.contains(&(icon + WORD)))
      .then_some(())?;
   let size = steps
      .iter()
      .filter_map(|step| match step.op {
         Op::Load { base, offset, .. } | Op::CmpMem { base, offset, .. } if base == kept => Some(offset),
         _ => None,
      })
      .max()?;
   Some(Badges {
      func,
      tag: usize::try_from(tag).ok()?,
      icon: usize::try_from(icon).ok()?,
      size: usize::try_from(size + WORD).ok()? & !7,
   })
}

fn extras(ix: &Index<'_>, call: &Step) -> Option<usize> {
   const REACH: usize = 32;
   const COUNT: isize = 0x10;
   let steps = ix.function(call.at)?.flat_steps();
   let from = steps.iter().position(|step| step.at == call.at)? + 1;
   let after = steps.get(from..)?;
   let end = after.iter().take(REACH).position(flow::calls)?;
   let listed = after[..end].iter().any(|step| {
      matches!(step.op, Op::Store {
         value: Value::Imm(2..=6),
         offset: COUNT,
         size: 8,
         ..
      })
   });
   (listed && matches!(after[end].op, Op::Call(_)) && rows::hookable(ix, &after[end]))
      .then_some(after[end].at)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct NodeSvg {
   pub new:   usize,
   pub push:  usize,
   pub color: usize,
   pub size:  usize,
}

const fn frame_reg(isa: Isa) -> Reg {
   match isa {
      Isa::X86_64 { win64: true } => 5,
      _ => isa.sp(),
   }
}

pub fn message_header(ix: &Index<'_>) -> Found<MessageHeader> {
   let anchor = one("header-app-tag template", &ix.text(HEADER_APP_TAG))?;
   let builders = ix.flat_loaders(anchor..anchor + 1);
   if !(2..=MAX_HEADER_BUILDERS).contains(&builders.len()) {
      return Err(format!(
         "the app tag template is loaded by {} functions",
         builders.len()
      ));
   }
   let starts = builders.iter().map(|func| func.start).collect::<Vec<_>>();
   let flat = builders
      .iter()
      .map(|func| (func.start, func.flat_steps()))
      .collect::<Vec<_>>();

   let child_nodes = flat
      .iter()
      .flat_map(|(_, steps)| steps)
      .filter_map(|step| {
         match step.op {
            Op::Call(callee) => Some(callee),
            _ => None,
         }
      })
      .filter(|&callee| is_child_node(ix, callee))
      .collect::<Vec<_>>();
   let child_node = only(child_nodes, "header child_node")?;

   let sites = flat
      .iter()
      .map(|(builder, steps)| name_site(ix, *builder, steps, &starts, child_node, anchor))
      .collect::<Found<Vec<_>>>()?;
   Ok(MessageHeader {
      badges: badges(ix, &starts, child_node),
      sites,
      child_node,
      svg: node_svg(ix, child_node)?,
   })
}

fn is_child_node(ix: &Index<'_>, func: usize) -> bool {
   const HEAD: usize = 20;
   let Some(child) = ix.isa.arg(1) else {
      return false;
   };
   let Ok(func) = ix.func(func) else {
      return false;
   };
   let steps = func.head(HEAD);
   let regs = regs_of(ix, &steps);
   let stack = |at: usize, base: Reg| {
      match regs[at][usize::from(base)] {
         Val::Stack(sp) => Some(sp),
         _ => None,
      }
   };
   let mut tags = Vec::new();
   let mut handles = Vec::new();
   let mut passed = true;
   for (at, step) in steps.iter().enumerate() {
      if flow::calls(step) {
         break;
      }
      let holds_child = passed;
      passed &= step.writes & 1 << child == 0;
      let (value, base, offset, size) = if let Op::Store {
         value,
         base,
         offset,
         size,
      } = step.op
      {
         (value, base, offset, size)
      } else {
         let Some((base, offset, size)) = clears(ix, step) else {
            continue;
         };
         (Value::Imm(0), base, offset, size)
      };
      let Some(sp) = stack(at, base) else {
         continue;
      };
      if size == 4 && ix.isa.is_zero(value) {
         tags.push(sp + offset);
      } else if size == 8 && holds_child && value == Value::Reg(child) {
         handles.push(sp + offset);
      }
   }
   tags.iter().any(|tag| handles.contains(&(tag + 8)))
}

fn feeder(isa: Isa, steps: &[Step], at: usize, reg: Reg) -> Option<(usize, usize)> {
   (0..at)
      .rev()
      .filter(|&from| flow::calls(&steps[from]))
      .find_map(|from| {
         let Op::Call(callee) = steps[from].op else {
            return None;
         };
         carries(isa, &steps[from + 1..], at - from - 1, isa.ret(), reg).then_some((from, callee))
      })
}

fn carries(isa: Isa, steps: &[Step], at: usize, entry: Reg, reg: Reg) -> bool {
   let mut kept = false;
   flow::follow(isa, &steps[..=at], entry, |step, holds| {
      if step.at == steps[at].at {
         kept = holds(reg);
      }
   });
   kept
}

fn origin(isa: Isa, steps: &[Step], at: usize, reg: Reg) -> Option<(usize, usize)> {
   #[derive(Clone, Copy, PartialEq, Eq)]
   enum Place {
      Reg(Reg),
      Slot(Reg, isize, u8),
   }
   let mut place = Place::Reg(reg);
   for from in (0..at).rev() {
      let step = &steps[from];
      match place {
         Place::Reg(reg) => {
            if flow::calls(step) && (reg == isa.ret() || isa.caller_saved() & 1 << reg != 0) {
               let Op::Call(callee) = step.op else {
                  return None;
               };
               return (reg == isa.ret()).then_some((from, callee));
            }
            if step.writes & 1 << reg == 0 {
               continue;
            }
            place = match step.op {
               Op::Move { dst, src } if dst == reg => Place::Reg(src),
               Op::Load {
                  reg: into,
                  base,
                  offset,
                  size: size @ (4 | 8),
               } if into == reg => Place::Slot(base, offset, size),
               Op::LoadPair {
                  regs,
                  base,
                  offset,
                  size: 8,
               } => {
                  let index = regs.iter().position(|&into| into == reg)?;
                  Place::Slot(base, offset + 8 * index.cast_signed(), 8)
               },
               _ => return None,
            };
         },
         Place::Slot(base, slot, width) => {
            match step.op {
               Op::Store {
                  value,
                  base: into,
                  offset,
                  size,
               } if into == base && offset == slot && size == width => {
                  let Value::Reg(value) = value else {
                     return None;
                  };
                  place = Place::Reg(value);
               },
               Op::StorePair {
                  values,
                  base: into,
                  offset,
                  size: 8,
               } if into == base && width == 8 && (offset == slot || offset + 8 == slot) => {
                  place = Place::Reg(values[usize::from(offset != slot)]);
               },
               _ if step.writes & 1 << base != 0 => return None,
               _ => {},
            }
         },
      }
   }
   None
}

fn frame_at(isa: Isa, regs: &Regs) -> Option<isize> {
   match regs[usize::from(frame_reg(isa))] {
      Val::Stack(frame) => Some(frame),
      _ => None,
   }
}

fn name_site(
   ix: &Index<'_>,
   builder: usize,
   steps: &[Step],
   builders: &[usize],
   child_node: usize,
   anchor: usize,
) -> Found<HeaderSite> {
   let isa = ix.isa;
   let (Some(node), Some(child)) = (isa.arg(0), isa.arg(1)) else {
      return Err("no argument registers".to_owned());
   };
   let only_builders = |producer: usize| {
      let callers = ix.func(producer).ok()?.flat_callers();
      let only = !callers.is_empty()
         && callers
            .iter()
            .all(|caller| builders.contains(&caller.start));
      only.then_some(callers.len())
   };
   let source = |at: usize| {
      let (_, producer) = feeder(isa, steps, at, child)?;
      Some((producer, only_builders(producer)?))
   };
   let made = |at: usize, arg: Reg| {
      let (from, producer) = origin(isa, steps, at, arg)?;
      if let Some(callers) = only_builders(producer) {
         return Some((producer, callers));
      }
      let (_, producer) = origin(isa, steps, from, node)?;
      Some((producer, only_builders(producer)?))
   };
   let regs = regs_of(ix, steps);
   let mut names = Vec::new();
   for (at, step) in steps.iter().enumerate() {
      if step.op != Op::Call(child_node) {
         continue;
      }
      if let Some((producer, callers)) = source(at) {
         names.push((*step, producer, callers, frame_at(isa, &regs[at])));
      }
   }
   let shared = |names: &[(Step, usize, usize, Option<isize>)]| {
      names
         .iter()
         .any(|&(_, _, callers, _)| callers == builders.len())
   };
   let alone = names.is_empty();
   if !shared(&names) {
      let pushed = if matches!(isa, Isa::X86_64 { .. }) {
         8
      } else {
         0
      };
      for (at, step) in steps.iter().enumerate() {
         let Op::Call(helper) = step.op else {
            continue;
         };
         let Ok(helper) = ix.func(helper) else {
            continue;
         };
         let callers = helper.flat_callers();
         if callers.is_empty() || callers.iter().any(|caller| caller.start != builder) {
            continue;
         }
         let direct = source(at).filter(|&(_, users)| alone || users == builders.len());
         let passed = direct.map(|found| (child, found)).or_else(|| {
            (1..4)
               .find_map(|index| {
                  let arg = isa.arg(index)?;
                  Some((arg, made(at, arg)?))
               })
               .filter(|&(_, (_, users))| alone || users == builders.len())
         });
         let Some((entry, (producer, users))) = passed else {
            continue;
         };
         let inner = helper.flat_steps();
         let inner_regs = regs_of(ix, &inner);
         let sp = match regs[at][usize::from(isa.sp())] {
            Val::Stack(sp) => Some(sp - pushed),
            _ => None,
         };
         for (site, call) in inner.iter().enumerate() {
            if call.op != Op::Call(child_node) {
               continue;
            }
            let adds_name = carries(isa, &inner, site, entry, child)
               || feeder(isa, &inner, site, child)
                  .is_some_and(|(from, _)| carries(isa, &inner, from, entry, node));
            if adds_name {
               let frame = sp
                  .zip(frame_at(isa, &inner_regs[site]))
                  .map(|(sp, at)| sp + at);
               names.push((*call, producer, users, frame));
            }
         }
      }
   }
   if names.is_empty() || !alone && !shared(&names) {
      for (at, step) in steps.iter().enumerate() {
         if step.op == Op::Call(child_node)
            && let Some((producer, callers)) = made(at, child)
            && (alone || callers == builders.len())
         {
            names.push((*step, producer, callers, frame_at(isa, &regs[at])));
         }
      }
   }
   let most = names
      .iter()
      .map(|&(_, _, callers, _)| callers)
      .max()
      .unwrap_or(0);
   names.retain(|&(_, _, callers, _)| callers == most);
   let (call, producer, _, frame) = one("header name add", &names)?;
   if matches!(isa, Isa::X86_64 { .. }) && !rows::hookable(ix, &call) {
      return Err(format!(
         "the header name call at {:#x} cannot be hooked",
         call.at
      ));
   }
   let frame = frame.ok_or("the frame is unknown at the header name call")?;
   let id = id_at(steps, &regs, anchor)?;
   Ok(HeaderSite {
      site: call.at,
      builder,
      producer,
      slot: usize::try_from(id - frame)
         .map_err(|_| format!("header message id below the frame ({id:#x})"))?,
      extras: extras(ix, &call),
   })
}

fn id_at(steps: &[Step], regs: &[Regs], anchor: usize) -> Found<isize> {
   let template = steps
      .iter()
      .position(|step| matches!(step.op, Op::Addr { target, .. } if target == anchor))
      .ok_or("header app tag load not decoded")?;
   (template.saturating_sub(ID_REACH)..template)
      .rev()
      .find_map(|at| {
         let (reg, ..) = steps[at].op.stored_reg()?;
         match regs[at][usize::from(reg)] {
            Val::Stack(id) => Some(id),
            _ => None,
         }
      })
      .ok_or_else(|| "header message id slot not found".to_owned())
}

fn node_svg(ix: &Index<'_>, child_node: usize) -> Found<NodeSvg> {
   const CALL_REACH: usize = 12;
   let news = ix
      .text(NODE_SVG)
      .into_iter()
      .flat_map(|path| ix.loads_of(path..path + 1))
      .filter_map(|(site, _)| {
         let steps = ix.function(site)?.flat_steps();
         let at = steps.iter().position(|step| step.at == site)?;
         steps[at + 1..steps.len().min(at + CALL_REACH)]
            .iter()
            .find_map(|step| {
               match step.op {
                  Op::Call(callee) => Some(callee),
                  _ => None,
               }
            })
      })
      .filter(|&callee| !svg_zeroes(ix, callee).is_empty())
      .collect::<Vec<_>>();
   let new = only(news, "node svg_new")?;

   let mut pushes = ix
      .call_sites(new)
      .into_iter()
      .filter_map(|site| leaf_push(ix, &ix.function(site)?.flat_steps(), site, new))
      .collect::<Vec<_>>();
   pushes.sort_unstable();
   pushes.dedup();
   let trees = ix.func(child_node)?.flat_callers();
   let score = |outlined: bool| {
      pushes
         .iter()
         .filter_map(|&(push, color)| {
            let size = leaf_size(ix, push, color, outlined).ok()?;
            let shared = ix.func(push).ok()?.flat_callers().and(&trees).len();
            Some((push, color, size, shared))
         })
         .collect::<Vec<_>>()
   };
   let mut scored = score(false);
   if scored.iter().all(|&(.., shared)| shared == 0) {
      scored = score(true);
   }
   let most = scored.iter().map(|&(.., shared)| shared).max().unwrap_or(0);
   let common = scored
      .into_iter()
      .filter(|&(.., shared)| shared == most && shared > 0)
      .map(|(push, color, size, _)| (push, color, size))
      .collect::<Vec<_>>();
   let (push, color, size) = one("node SVG leaf push", &common)?;
   if !svg_zeroes(ix, new).contains(&color) || !(4..size.saturating_sub(4)).contains(&color) {
      return Err(format!("node SVG color at {color:#x}"));
   }
   Ok(NodeSvg {
      new,
      push,
      color,
      size,
   })
}

fn svg_zeroes(ix: &Index<'_>, func: usize) -> Vec<usize> {
   const HEAD: usize = 24;
   let out = ix.isa.sret();
   let Ok(func) = ix.func(func) else {
      return Vec::new();
   };
   let steps = func.head(HEAD);
   let Some(kept) = steps.iter().find_map(|step| {
      match step.op {
         Op::Move { dst, src } if src == out => Some(dst),
         _ => None,
      }
   }) else {
      return Vec::new();
   };
   let Some(path) = steps.iter().find_map(|step| {
      match step.op {
         Op::Offset { reg, base, offset } if reg == out && base == out && offset >= 8 => {
            Some(offset)
         },
         _ => None,
      }
   }) else {
      return Vec::new();
   };
   steps
      .iter()
      .filter_map(|step| {
         match step.op {
            Op::Store {
               value,
               base,
               offset,
               size: 4,
            } if base == kept && ix.isa.is_zero(value) && (4..path).contains(&offset) => {
               usize::try_from(offset).ok()
            },
            _ => None,
         }
      })
      .collect()
}

fn leaf_push(ix: &Index<'_>, steps: &[Step], site: usize, new: usize) -> Option<(usize, usize)> {
   let isa = ix.isa;
   let leaf_arg = isa.arg(1)?;
   let regs = regs_of(ix, steps);
   let at = steps
      .iter()
      .position(|step| step.at == site && step.op == Op::Call(new))?;
   let Val::Stack(leaf) = regs[at][usize::from(isa.sret())] else {
      return None;
   };
   let mut tag = None;
   for (index, step) in steps.iter().enumerate().skip(at + 1).take(PUSH_REACH) {
      let regs = &regs[index];
      let stack = |base: Reg| {
         match regs[usize::from(base)] {
            Val::Stack(sp) => Some(sp),
            _ => None,
         }
      };
      let is_one = |reg: Reg| regs[usize::from(reg)] == Val::Imm(1);
      match step.op {
         Op::Store {
            value,
            base,
            offset,
            size: 4,
         } if flow::imm_of(value, regs) == Some(1) => {
            tag = stack(base).map(|sp| sp + offset);
         },
         Op::StorePair {
            values,
            base,
            offset,
            size: 4,
         } => {
            if let Some(slot) = values.iter().position(|&reg| is_one(reg)) {
               tag = stack(base).map(|sp| sp + offset + 4 * slot.cast_signed());
            }
         },
         Op::Call(push) if matches!(regs[usize::from(leaf_arg)], Val::Stack(_)) => {
            return Some((push, usize::try_from(tag? - leaf).ok()?));
         },
         _ => {},
      }
   }
   None
}

fn leaf_size(ix: &Index<'_>, push: usize, color: usize, outlined: bool) -> Found<usize> {
   let isa = ix.isa;
   let (Some(first), Some(second)) = (isa.arg(0), isa.arg(1)) else {
      return Err("no argument registers".to_owned());
   };
   let push = ix.func(push)?;
   let callees = if outlined {
      push
         .flat_steps()
         .iter()
         .filter_map(|step| {
            match step.op {
               Op::Call(callee) => ix.func(callee).ok().map(|callee| callee.flat_steps()),
               _ => None,
            }
         })
         .collect::<Vec<_>>()
   } else {
      Vec::new()
   };
   let boxes = push.call(0).ok().map(|callee| callee.steps());
   let mut sizes = [Some(push.steps()), boxes]
      .into_iter()
      .flatten()
      .chain(callees)
      .flat_map(|steps| {
         let regs = regs_of(ix, &steps);
         steps
            .iter()
            .zip(&regs)
            .filter_map(|(step, regs)| {
               if !matches!(step.op, Op::Call(_)) {
                  return None;
               }
               let size = match (regs[usize::from(first)], regs[usize::from(second)]) {
                  (Val::Imm(8), Val::Imm(size)) | (Val::Imm(size), Val::Imm(8)) => size,
                  (Val::Imm(size), _) if aligns_by_8(ix, step) => size,
                  _ => return None,
               };
               usize::try_from(size)
                  .ok()
                  .filter(|&size| color + 8 <= size && size <= 0x100)
            })
            .collect::<Vec<_>>()
      })
      .collect::<Vec<_>>();
   sizes.sort_unstable();
   sizes.dedup();
   match sizes[..] {
      [size] => Ok(size),
      [] => Err("node SVG leaf size not found".to_owned()),
      _ => Err(format!("node SVG leaf sizes {sizes:#x?}")),
   }
}

fn aligns_by_8(ix: &Index<'_>, call: &Step) -> bool {
   const SHORT: usize = 0x40;
   let (Op::Call(callee), Some(first)) = (call.op, ix.isa.arg(0)) else {
      return false;
   };
   let Some(callee) = ix.func(callee).ok().filter(|callee| callee.size() <= SHORT) else {
      return false;
   };
   let steps = callee.steps();
   steps
      .iter()
      .zip(&regs_of(ix, &steps))
      .any(|(step, regs)| matches!(step.op, Op::Call(_)) && regs[usize::from(first)] == Val::Imm(8))
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct NodeText {
   pub new:   usize,
   pub color: usize,
   pub push:  usize,
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct NameStyle {
   pub typography:  usize,
   pub style:       u32,
   pub scale:       usize,
   pub line_height: usize,
   pub height:      f32,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct NameColor {
   pub producers: Vec<usize>,
}

pub fn name_color(ix: &Index<'_>, header: &MessageHeader) -> Found<NameColor> {
   const REACH: usize = 0x100;
   let color = ix.isa.arg(3).ok_or("no fourth argument register")?;
   let mut producers = header
      .sites
      .iter()
      .map(|site| site.producer)
      .collect::<Vec<_>>();
   producers.sort_unstable();
   producers.dedup();
   producers.retain(|&producer| {
      let Ok(func) = ix.func(producer) else {
         return false;
      };
      let flat = func.flat_steps();
      let mut tagged = false;
      flow::follow(ix.isa, &flat[..flat.len().min(REACH)], color, |step, holds| {
         if let Op::CmpMem {
            base,
            offset: 0,
            size: 1 | 4,
            value: 0,
         }
         | Op::Load {
            base,
            offset: 0,
            size: 1 | 4,
            ..
         } = step.op
         {
            tagged |= holds(base);
         }
         if let Native::Arm64(Insn::Writeback {
            rn,
            imm: 4,
            load: true,
            ..
         }) = step.native
         {
            tagged |= holds(rn);
         }
      });
      tagged
   });
   if producers.is_empty() {
      return Err("no header name producer reads a color tag".into());
   }
   Ok(NameColor { producers })
}

fn builders(header: &MessageHeader) -> Vec<usize> {
   let mut builders = header
      .sites
      .iter()
      .map(|site| site.builder)
      .collect::<Vec<_>>();
   builders.sort_unstable();
   builders.dedup();
   builders
}

fn reads(ix: &Index<'_>, step: &Step) -> u32 {
   use iced_x86::{
      Decoder,
      DecoderOptions,
      InstructionInfoFactory,
      OpAccess,
   };
   let bit = |reg: Reg| 1_u32 << reg;
   if let Native::X86(_) = step.native {
      let Some(code) = ix.image.read(step.at, usize::from(step.len)) else {
         return u32::MAX;
      };
      let insn = Decoder::with_ip(64, code, step.at as u64, DecoderOptions::NONE).decode();
      let mut factory = InstructionInfoFactory::new();
      return factory
         .info(&insn)
         .used_registers()
         .iter()
         .filter(|used| {
            matches!(
               used.access(),
               OpAccess::Read | OpAccess::CondRead | OpAccess::ReadWrite | OpAccess::ReadCondWrite
            )
         })
         .filter_map(|used| {
            let full = used.register().full_register();
            if !full.is_gpr64() {
               return None;
            }
            Reg::try_from(full.number()).ok().map(bit)
         })
         .fold(0, |mask, reg| mask | reg);
   }
   match step.op {
      Op::Move { src, .. } => bit(src),
      Op::Offset { base, .. }
      | Op::Load { base, .. }
      | Op::LoadPair { base, .. }
      | Op::CmpMem { base, .. }
      | Op::TestMem { base, .. }
      | Op::Atomic { base, .. }
      | Op::VecLoad { base, .. }
      | Op::VecStore { base, .. }
      | Op::VecLoadPair { base, .. }
      | Op::VecStorePair { base, .. }
      | Op::Store {
         value: Value::Imm(_),
         base,
         ..
      } => bit(base),
      Op::Store {
         value: Value::Reg(value),
         base,
         ..
      } => bit(base) | bit(value),
      Op::StorePair {
         values: [first, second],
         base,
         ..
      } => bit(base) | bit(first) | bit(second),
      Op::LoadIndexed { base, index, .. } => bit(base) | bit(index),
      Op::Cmp { reg, .. } => bit(reg),
      Op::Call(_) | Op::Jump(_) | Op::Branch(_) | Op::Addr { .. } | Op::Imm { .. } | Op::Ret => 0,
      Op::Global { .. } | Op::VecGlobal { .. } | Op::Other => u32::MAX,
   }
}

pub(crate) fn takes_nothing(ix: &Index<'_>, func: usize) -> bool {
   const HEAD: usize = 8;
   let args = (0..4)
      .filter_map(|index| ix.isa.arg(index))
      .fold(0_u32, |mask, reg| mask | 1 << reg);
   let Ok(func) = ix.func(func) else {
      return false;
   };
   for step in func.head(HEAD) {
      if flow::calls(&step) || matches!(step.op, Op::Jump(_) | Op::Ret) {
         return true;
      }
      if reads(ix, &step) & args != 0 {
         return false;
      }
   }
   false
}

fn converts_color(ix: &Index<'_>, func: usize, push_child: usize) -> bool {
   let isa = ix.isa;
   let (Some(first), Some(color)) = (isa.arg(0), isa.arg(1)) else {
      return false;
   };
   let Ok(func) = ix.func(func) else {
      return false;
   };
   let steps = func.flat_steps();
   let mut calls = Vec::new();
   for (at, step) in steps.iter().enumerate() {
      match step.op {
         Op::Call(callee) => calls.push((at, callee)),
         Op::Jump(target) if !(func.start..func.end).contains(&target) => {
            calls.push((at, target));
            break;
         },
         Op::Ret => break,
         _ => {},
      }
   }
   let [(convert, _), (set, callee)] = calls.as_slice() else {
      return false;
   };
   if *callee == push_child {
      return false;
   }
   let into_arg = if isa.sret() == first { color } else { first };
   let regs = regs_of(ix, &steps);
   let into = regs[*convert][usize::from(isa.sret())];
   carries(isa, &steps, *convert, color, into_arg)
      && matches!(into, Val::Stack(_))
      && regs[*set][usize::from(color)] == into
      && !isa
         .arg(2)
         .is_some_and(|third| matches!(regs[*set][usize::from(third)], Val::Addr(_)))
}

fn passed_kind(ix: &Index<'_>, steps: &[Step], push: usize, kind_arg: Reg) -> Option<usize> {
   steps
      .iter()
      .zip(regs_of(ix, steps))
      .find_map(|(step, regs)| {
         match (step.op, regs[usize::from(kind_arg)]) {
            (Op::Call(target) | Op::Jump(target), Val::Addr(kind)) if target == push => Some(kind),
            _ => None,
         }
      })
}

fn text_push(ix: &Index<'_>, child_node: usize) -> Found<(usize, usize)> {
   const HEAD: usize = 24;
   let kind_arg = ix.isa.arg(2).ok_or("no argument registers")?;
   let child_node = ix.func(child_node)?;
   let push_child = child_node.call(0)?;
   let kind_of = |steps: &[Step]| passed_kind(ix, steps, push_child.start, kind_arg);
   let head = |func: &Func<'_>| {
      let mut steps = func.flat_steps();
      steps.truncate(HEAD);
      steps
   };
   let Some(child_kind) = kind_of(&head(&child_node)) else {
      return inlined_text_push(ix, &child_node);
   };
   let pushes = push_child
      .flat_callers()
      .iter()
      .filter_map(|func| {
         let steps = head(func);
         let regs = regs_of(ix, &steps);
         let tags_text = steps.iter().zip(&regs).any(|(step, regs)| {
            let Op::Store {
               value,
               base,
               offset: 0,
               size: 4,
            } = step.op
            else {
               return false;
            };
            flow::imm_of(value, regs) == Some(1) && matches!(regs[usize::from(base)], Val::Stack(_))
         });
         let kind = kind_of(&steps)?;
         let own = kind == child_kind;
         (tags_text && (own || same_kind(ix, kind, child_kind))).then_some((
            func.start,
            func.end - func.start,
            own,
         ))
      })
      .collect::<Vec<_>>();
   let owns = pushes
      .iter()
      .filter(|&&(_, _, own)| own)
      .map(|&(push, ..)| push)
      .collect::<Vec<_>>();
   let push = if owns.is_empty() && pushes.windows(2).all(|pair| pair[0].1 == pair[1].1) {
      pushes
         .first()
         .map(|&(push, ..)| push)
         .ok_or("node push_text matched 0 times")?
   } else {
      one("node push_text", &owns)?
   };
   Ok((push_child.start, push))
}

fn pushed_leaf(ix: &Index<'_>, func: &Func<'_>) -> Option<([usize; 2], u64)> {
   const PUSH_MAX: usize = 0x180;
   let leaf_arg = ix.isa.arg(1)?;
   if func.size() > PUSH_MAX {
      return None;
   }
   let mut steps = func.flat_steps();
   let end = steps.iter().position(|step| step.op == Op::Ret)?;
   steps.truncate(end);
   let regs = regs_of(ix, &steps);
   let &[(_, unique), (push, children)] = &calls_in(&steps)[..] else {
      return None;
   };
   let Val::Stack(leaf) = regs[push][usize::from(leaf_arg)] else {
      return None;
   };
   let tag = steps[..push]
      .iter()
      .zip(&regs)
      .rev()
      .find_map(|(step, regs)| {
         let (value, base, offset) = match step.op {
            Op::Store {
               value,
               base,
               offset,
               size: 4,
            } => (value, base, offset),
            _ => {
               let (base, offset, size) = clears(ix, step)?;
               (size == 4).then_some((Value::Imm(0), base, offset))?
            },
         };
         let Val::Stack(slot) = regs[usize::from(base)] else {
            return None;
         };
         if slot + offset != leaf {
            return None;
         }
         if ix.isa.is_zero(value) {
            Some(0)
         } else {
            flow::imm_of(value, regs)
         }
      })?;
   Some(([unique, children], tag))
}

fn inlined_text_push(ix: &Index<'_>, child_node: &Func<'_>) -> Found<(usize, usize)> {
   let Some((calls, 0)) = pushed_leaf(ix, child_node) else {
      return Err("child_node passes no node kind".to_owned());
   };
   let mut pushes = ix
      .func(calls[1])?
      .flat_callers()
      .iter()
      .filter(|func| pushed_leaf(ix, func) == Some((calls, 1)))
      .map(|func| (func.start.abs_diff(child_node.start), func.start))
      .collect::<Vec<_>>();
   pushes.sort_unstable();
   let &(_, push) = pushes.first().ok_or("node push_text matched 0 times")?;
   let shape = |func: usize| {
      let func = ix.func(func).ok()?;
      if ix.isa == Isa::Aarch64 {
         return Some(vec![None; func.size()]);
      }
      let steps = func.flat_steps();
      let end = steps.iter().position(|step| step.op == Op::Ret)?;
      Some(
         steps[..end]
            .iter()
            .map(|step| rows::decode(ix, step).map(|insn| insn.mnemonic()))
            .collect::<Vec<_>>(),
      )
   };
   let first = shape(push);
   if pushes.iter().any(|&(_, other)| shape(other) != first) {
      return Err("the node push_text copies differ".to_owned());
   }
   Ok((calls[1], push))
}

pub fn node_text(ix: &Index<'_>, header: &MessageHeader) -> Found<NodeText> {
   let isa = ix.isa;
   let node = isa.arg(0).ok_or("no argument registers")?;
   let (push_child, push) = text_push(ix, header.child_node)?;

   let builders = builders(header);
   let ret = isa.ret();
   let mut opens = Vec::<usize>::new();
   let mut colors = Vec::<(usize, usize)>::new();
   for &builder in &builders {
      let steps = ix.func(builder)?.flat_steps();
      for (at, step) in steps.iter().enumerate() {
         let Op::Call(target) = step.op else {
            continue;
         };
         let next = (at + 1..steps.len()).find(|&index| flow::calls(&steps[index]));
         if next.is_some_and(|next| carries(isa, &steps[at + 1..], next - at - 1, ret, node))
            && takes_nothing(ix, target)
         {
            opens.push(target);
         }
         if converts_color(ix, target, push_child) {
            colors.push((target, builder));
         }
      }
   }
   let count = |func: usize| opens.iter().filter(|&&open| open == func).count();
   let most = opens.iter().map(|&func| count(func)).max().unwrap_or(0);
   let news = opens
      .iter()
      .copied()
      .filter(|&func| most >= 2 && count(func) == most)
      .collect::<Vec<_>>();
   let new = only(news, "node_new")?;
   colors.sort_unstable();
   colors.dedup();
   let shared = colors
      .iter()
      .map(|&(func, _)| func)
      .filter(|&func| colors.iter().filter(|&&(other, _)| other == func).count() == builders.len())
      .collect::<Vec<_>>();
   let color = only(shared, "node text_color")?;
   Ok(NodeText { new, color, push })
}

fn same_kind(ix: &Index<'_>, first: usize, second: usize) -> bool {
   if !matches!(ix.isa, Isa::Aarch64) {
      return rows::same_code(ix, first, second);
   }
   let calls_of = |start: usize| {
      let steps = ix.func(start).ok()?.flat_steps();
      let end = steps.iter().position(|step| step.op == Op::Ret)?;
      Some(
         steps[..end]
            .iter()
            .filter_map(|step| {
               match step.op {
                  Op::Call(target) => Some(target),
                  _ => None,
               }
            })
            .collect::<Vec<_>>(),
      )
   };
   calls_of(first).is_some_and(|calls| !calls.is_empty() && Some(calls) == calls_of(second))
}

pub fn name_style(ix: &Index<'_>, header: &MessageHeader) -> Found<NameStyle> {
   let mut funcs = builders(header);
   for builder in builders(header) {
      funcs.extend(ix.func(builder)?.calls());
   }
   funcs.sort_unstable();
   funcs.dedup();
   let mut styles = funcs
      .into_iter()
      .filter_map(|func| styles_name(ix, func))
      .collect::<Vec<_>>();
   styles.sort_by_key(|style| style.typography);
   styles.dedup();
   one("name style", &styles)
}

fn styles_name(ix: &Index<'_>, func: usize) -> Option<NameStyle> {
   const HEIGHT: usize = 36;
   let steps = ix.func(func).ok()?.flat_steps();
   (0..steps.len()).find_map(|at| {
      let (call, typography, style) = picks_style(ix, &steps, at)?;
      let after = &steps[call + 1..steps.len().min(call + HEIGHT + 12)];
      let called = after.windows(2).enumerate().find_map(|(load, pair)| {
         let (
            Op::Global {
               target,
               store: false,
            },
            Op::Call(scale),
         ) = (pair[0].op, pair[1].op)
         else {
            return None;
         };
         let height = f32::from_le_bytes(ix.image.read(target, 4)?.try_into().ok()?);
         let line_height = after[load + 2..].iter().find_map(|step| {
            match step.op {
               Op::Call(callee) => Some(callee),
               _ => None,
            }
         })?;
         (8.0..=64.0)
            .contains(&height)
            .then_some((scale, line_height, height))
      });
      let (scale, line_height, height) = called.or_else(|| inlined_scale(ix, after))?;
      Some(NameStyle {
         typography,
         style,
         scale,
         line_height,
         height,
      })
   })
}

fn picks_style(ix: &Index<'_>, steps: &[Step], at: usize) -> Option<(usize, usize, u32)> {
   const PICK: usize = 12;
   let arg1 = ix.isa.arg(1)?;
   let small = |offset: isize| u32::try_from(offset).ok().filter(|&style| style < 0x100);
   match steps[at].op {
      Op::Offset { reg, base, offset } if reg == base && reg != ix.isa.sp() => {
         let style = small(offset)?;
         let window = &steps[at + 1..steps.len().min(at + PICK)];
         let call = window
            .iter()
            .position(|step| matches!(step.op, Op::Call(_)))?;
         let moved = reg == arg1 || window[..call].iter().any(|step| {
            step.op
               == Op::Move {
                  dst: arg1,
                  src: reg,
               }
         });
         let Op::Call(typography) = window[call].op else {
            return None;
         };
         moved.then_some((at + 1 + call, typography, style))
      },
      Op::Call(typography) => {
         let (_, picker) = origin(ix.isa, steps, at, arg1)?;
         let picker = ix.func(picker).ok()?;
         if picker.size() > 0x10 {
            return None;
         }
         let (arg, ret) = (ix.isa.arg(0)?, ix.isa.ret());
         let style = picker.flat_steps().iter().find_map(|step| {
            match step.op {
               Op::Offset { reg, base, offset } if reg == ret && base == arg => small(offset),
               _ => None,
            }
         })?;
         (style != 0).then_some((at, typography, style))
      },
      _ => None,
   }
}

fn calls_in(steps: &[Step]) -> Vec<(usize, usize)> {
   steps
      .iter()
      .enumerate()
      .filter_map(|(at, step)| {
         match step.op {
            Op::Call(callee) => Some((at, callee)),
            _ => None,
         }
      })
      .collect()
}

fn thread_local(ix: &Index<'_>, getter: usize) -> Option<usize> {
   const GETTER_MAX: usize = 0x10;
   let arg = ix.isa.arg(0)?;
   let getter = ix
      .func(getter)
      .ok()
      .filter(|func| func.size() <= GETTER_MAX)?;
   let mut slots = getter.flat_steps().into_iter().filter_map(|step| {
      match step.op {
         Op::Addr { reg, target } => Some((reg, target)),
         _ => None,
      }
   });
   let (reg, slot) = slots.next()?;
   (reg == arg && slots.next().is_none()).then_some(slot)
}

fn scale_keys(ix: &Index<'_>, steps: &[Step], calls: &[(usize, usize)]) -> Option<[usize; 2]> {
   let &[(flag, _), (first, read), (second, again)] = calls else {
      return None;
   };
   if read != again {
      return None;
   }
   let arg = ix.isa.arg(0)?;
   let key = |from: usize, to: usize| {
      steps[from..to].iter().rev().find_map(|step| {
         match step.op {
            Op::Addr { reg, target } if reg == arg => {
               let key = ix.image.read_usize(target)?;
               Some(thread_local(ix, key).unwrap_or(key))
            },
            _ => None,
         }
      })
   };
   Some([key(flag, first)?, key(first, second)?])
}

fn inlined_scale(ix: &Index<'_>, steps: &[Step]) -> Option<(usize, usize, f32)> {
   let calls = calls_in(steps);
   calls.windows(4).find_map(|calls| {
      let [flag, read, _, line_height] = [calls[0], calls[1], calls[2], calls[3]];
      let keys = scale_keys(ix, steps, &calls[..3])?;
      let height = steps[read.0..calls[2].0].iter().find_map(|step| {
         let Op::Global {
            target,
            store: false,
         } = step.op
         else {
            return None;
         };
         let height = f32::from_le_bytes(ix.image.read(target, 4)?.try_into().ok()?);
         (8.0..=64.0).contains(&height).then_some(height)
      })?;
      let scale = ix
         .func(flag.1)
         .ok()?
         .flat_callers()
         .iter()
         .find(|func| scales(ix, func, [flag.1, read.1, read.1], keys))?
         .start;
      Some((scale, line_height.1, height))
   })
}

fn scales(ix: &Index<'_>, func: &Func<'_>, callees: [usize; 3], keys: [usize; 2]) -> bool {
   use iced_x86::{
      FlowControl,
      Mnemonic,
      OpKind,
      Register,
   };
   const SCALE_MAX: usize = 0x80;
   if func.size() > SCALE_MAX || func.calls() != callees {
      return false;
   }
   let steps = func.flat_steps();
   let calls = calls_in(&steps);
   if calls.len() != callees.len() {
      return false;
   }
   let code = steps
      .iter()
      .map(|step| rows::decode(ix, step))
      .collect::<Option<Vec<_>>>()
      .unwrap_or_default();
   let Some(entry) = code.get(..calls[0].0) else {
      return false;
   };
   let Some(kept) = entry
      .iter()
      .find(|insn| insn.op1_kind() == OpKind::Register && insn.op1_register() == Register::XMM0)
   else {
      return false;
   };
   let on_stack = |base: Register| matches!(base, Register::RSP | Register::RBP);
   let is_kept = |insn: &iced_x86::Instruction, op: u32| {
      match kept.op0_kind() {
         OpKind::Register => {
            insn.op_kind(op) == OpKind::Register && insn.op_register(op) == kept.op0_register()
         },
         _ => {
            insn.op_kind(op) == OpKind::Memory
               && insn.memory_base() == kept.memory_base()
               && insn.memory_displacement64() == kept.memory_displacement64()
         },
      }
   };
   let products = code
      .iter()
      .filter(|insn| insn.mnemonic() == Mnemonic::Mulss)
      .count();
   let uses_kept = code[calls[1].0..calls[2].0]
      .iter()
      .any(|insn| insn.mnemonic() == Mnemonic::Mulss && (is_kept(insn, 0) || is_kept(insn, 1)));
   products == 2
      && uses_kept
      && entry
         .iter()
         .all(|insn| insn.flow_control() == FlowControl::Next)
      && code.iter().all(|insn| {
         matches!(insn.mnemonic(), Mnemonic::Lea | Mnemonic::Call)
            || (0..insn.op_count()).all(|op| insn.op_kind(op) != OpKind::Memory)
            || on_stack(insn.memory_base())
      })
      && scale_keys(ix, &steps, &calls) == Some(keys)
}

const TOOLTIP_KEY: &[u8] = b"SUPPRESS_NOTIFICATIONS_TOOLTIP";
const IMAGE_NEW_MAX: usize = 0xC0;
const IMAGE_LEAF_MAX: usize = 0x100;
const IMAGE_PUSH_REACH: usize = 32;
const TOOLTIP_WRAPPER_MAX: usize = 0x40;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct NodeImage {
   pub new:  usize,
   pub push: usize,
   pub size: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct NodeTooltip {
   pub id:      usize,
   pub tooltip: usize,
}

fn text_of(ix: &Index<'_>, header: &MessageHeader) -> Found<usize> {
   const HEAD: usize = 16;
   ix.func(header.svg.new)?
      .head(HEAD)
      .iter()
      .find_map(|step| {
         match step.op {
            Op::Call(callee) => Some(callee),
            _ => None,
         }
      })
      .ok_or_else(|| "node svg_new makes no string".to_owned())
}

pub fn node_image(ix: &Index<'_>, header: &MessageHeader) -> Found<NodeImage> {
   if !matches!(ix.isa, Isa::X86_64 { .. }) {
      return Err("node images are only located on x86".to_owned());
   }
   let text = text_of(ix, header)?;
   let mut news = ix
      .func(text)?
      .flat_callers()
      .iter()
      .filter(|func| func.start != header.svg.new && func.size() <= IMAGE_NEW_MAX)
      .filter_map(|func| image_new_shape(ix, func, text).map(|size| (func.start, size)))
      .collect::<Vec<_>>();
   news.sort_unstable();
   news.dedup();
   let (new, size) = one("node image new", &news)?;
   let a0 = ix.isa.arg(0).ok_or("no argument registers")?;
   let a1 = ix.isa.arg(1).ok_or("no argument registers")?;
   let mut pushes = Vec::<usize>::new();
   for caller in ix.func(new)?.flat_callers().iter() {
      let steps = caller.flat_steps();
      let regs = regs_of(ix, &steps);
      for (at, step) in steps.iter().enumerate() {
         if step.op != Op::Call(new) {
            continue;
         }
         let end = steps.len().min(at + IMAGE_PUSH_REACH);
         for next in at + 1..end {
            let Op::Call(push) = steps[next].op else {
               continue;
            };
            let state = &regs[next];
            if matches!(state[usize::from(a1)], Val::Stack(_))
               && !matches!(state[usize::from(a0)], Val::Stack(_))
               && boxes_leaf(ix, push, size)
            {
               pushes.push(push);
               break;
            }
         }
      }
   }
   let count = |push: usize| pushes.iter().filter(|&&other| other == push).count();
   let most = pushes.iter().map(|&push| count(push)).max().unwrap_or(0);
   let common = pushes
      .iter()
      .copied()
      .filter(|&push| most >= 2 && count(push) == most)
      .collect::<Vec<_>>();
   let push = only(common, "node image push")?;
   Ok(NodeImage { new, push, size })
}

fn image_new_shape(ix: &Index<'_>, func: &Func<'_>, text: usize) -> Option<usize> {
   use iced_x86::{
      Decoder,
      DecoderOptions,
      Mnemonic,
      OpKind,
      Register,
   };
   let a0 = ix.isa.arg(0)?;
   let steps = func.steps();
   let calls = steps
      .iter()
      .filter_map(|step| {
         match step.op {
            Op::Call(callee) => Some(callee),
            _ => None,
         }
      })
      .collect::<Vec<_>>();
   if calls != [text] {
      return None;
   }
   let call = steps.iter().position(|step| step.op == Op::Call(text))?;
   let kept = steps[..call].iter().find_map(|step| {
      match step.op {
         Op::Move { dst, src } if src == a0 && dst != a0 => Some(dst),
         _ => None,
      }
   })?;
   let url = steps[..call].iter().find_map(|step| {
      match step.op {
         Op::Offset { reg, base, offset } if reg == a0 && base == a0 => Some(offset),
         _ => None,
      }
   })?;
   if !(0x18..0x100).contains(&url) {
      return None;
   }
   let mut end = url + 0x18;
   let mut unset = false;
   for step in &steps[call + 1..] {
      if let Op::Store {
         value,
         base,
         offset,
         size,
      } = step.op
         && base == kept
      {
         end = end.max(offset + isize::from(size));
         unset |= size == 1 && value == Value::Imm(0xFF);
      }
   }
   let code = ix.image.read(func.start, func.size())?;
   let mut decoder = Decoder::with_ip(64, code, func.start as u64, DecoderOptions::NONE);
   let mut floats = Vec::new();
   for insn in &mut decoder {
      if insn.mnemonic() == Mnemonic::Movss
         && insn.op0_kind() == OpKind::Memory
         && insn.op1_kind() == OpKind::Register
         && insn.memory_index() == Register::None
         && insn.memory_base().is_gpr64()
         && Reg::try_from(insn.memory_base().number()).ok() == Some(kept)
      {
         floats.push(insn.memory_displacement64().cast_signed() as isize);
      }
   }
   floats.sort_unstable();
   let [width, height] = floats[..] else {
      return None;
   };
   if height != width + 4 || width <= url {
      return None;
   }
   end = end.max(height + 4);
   let size = usize::try_from((end + 7) & !7).ok()?;
   (unset && size <= IMAGE_LEAF_MAX).then_some(size)
}

fn boxes_leaf(ix: &Index<'_>, func: usize, size: usize) -> bool {
   const DEPTH: usize = 2;
   const WIDE: usize = 0x400;
   let (Some(first), Some(second)) = (ix.isa.arg(0), ix.isa.arg(1)) else {
      return false;
   };
   let boxed = (size + 0x10) as u64;
   let mut seen = Vec::new();
   let mut level = vec![func];
   for _ in 0..=DEPTH {
      let mut next = Vec::new();
      for start in level {
         if seen.contains(&start) {
            continue;
         }
         seen.push(start);
         let Ok(func) = ix.func(start) else {
            continue;
         };
         if func.size() > WIDE {
            continue;
         }
         let steps = func.steps();
         let regs = regs_of(ix, &steps);
         for (step, state) in steps.iter().zip(&regs) {
            let Op::Call(callee) = step.op else {
               continue;
            };
            let args = (state[usize::from(first)], state[usize::from(second)]);
            if matches!(args, (Val::Imm(8), Val::Imm(n)) | (Val::Imm(n), Val::Imm(8)) if n == boxed) {
               return true;
            }
            next.push(callee);
         }
      }
      level = next;
   }
   false
}

pub fn node_tooltip(ix: &Index<'_>, header: &MessageHeader) -> Found<NodeTooltip> {
   if !matches!(ix.isa, Isa::X86_64 { .. }) {
      return Err("node tooltips are only located on x86".to_owned());
   }
   let text = text_of(ix, header)?;
   let mut ids = Vec::new();
   let mut tips = Vec::new();
   for key in ix.text(TOOLTIP_KEY) {
      for func in ix.flat_loaders(key..key + 1).iter() {
         let mut callees = func.calls();
         callees.sort_unstable();
         callees.dedup();
         for callee in callees {
            if sets_id(ix, callee, text) {
               ids.push(callee);
            }
            if sets_tooltip(ix, callee) {
               tips.push(callee);
            }
         }
      }
   }
   Ok(NodeTooltip {
      id:      only(ids, "node set_id")?,
      tooltip: only(tips, "node set_tooltip")?,
   })
}

fn sets_id(ix: &Index<'_>, func: usize, text: usize) -> bool {
   const HEAD: usize = 24;
   let (Some(a1), Some(a2)) = (ix.isa.arg(1), ix.isa.arg(2)) else {
      return false;
   };
   let Ok(func) = ix.func(func) else {
      return false;
   };
   let steps = func.head(HEAD);
   let Some(call) = steps.iter().position(|step| matches!(step.op, Op::Call(_))) else {
      return false;
   };
   if steps[call].op != Op::Call(text) {
      return false;
   }
   let mut aliases = vec![a1];
   let (mut ptr, mut len) = (false, false);
   for step in &steps[..call] {
      match step.op {
         Op::Move { dst, src } => {
            let carried = aliases.contains(&src);
            aliases.retain(|&alias| alias != dst);
            if carried {
               aliases.push(dst);
            }
         },
         Op::Load {
            reg,
            base,
            offset,
            size: 8,
         } => {
            let from_arg = aliases.contains(&base);
            if reg == a1 && offset == 8 && from_arg {
               ptr = true;
            }
            if reg == a2 && offset == 0x10 && from_arg {
               len = true;
            }
            aliases.retain(|&alias| alias != reg);
         },
         _ => {},
      }
   }
   ptr && len
}

fn sets_tooltip(ix: &Index<'_>, func: usize) -> bool {
   let (Some(a2), Some(a3)) = (ix.isa.arg(2), ix.isa.arg(3)) else {
      return false;
   };
   let Ok(func) = ix.func(func) else {
      return false;
   };
   if func.size() > TOOLTIP_WRAPPER_MAX {
      return false;
   }
   let steps = func.steps();
   let regs = regs_of(ix, &steps);
   let calls = steps
      .iter()
      .enumerate()
      .filter(|(_, step)| match step.op {
         Op::Call(_) => true,
         Op::Jump(target) => !(func.start..func.end).contains(&target),
         _ => false,
      })
      .map(|(at, _)| at)
      .collect::<Vec<_>>();
   let [call] = calls[..] else {
      return false;
   };
   let zeroed = |reg: Reg| regs[call][usize::from(reg)] == Val::Imm(0);
   if let Some(a4) = ix.isa.arg(4) {
      return zeroed(a2) && zeroed(a3) && zeroed(a4);
   }
   let stacked = steps[..call].iter().zip(&regs).any(|(step, state)| {
      matches!(
         step.op,
         Op::Store { value: Value::Imm(0), base, size: 4, .. }
            if base == ix.isa.sp() || matches!(state[usize::from(base)], Val::Stack(_))
      )
   });
   zeroed(a2) && zeroed(a3) && stacked
}
