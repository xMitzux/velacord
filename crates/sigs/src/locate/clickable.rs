use std::collections::{
   BTreeMap,
   HashMap,
};

use crate::{
   Found,
   index::{
      CodeMap,
      Func,
      Isa,
      Op,
      Place,
      Reg,
      Step,
      Value,
      flow,
   },
   locate::{
      channel,
      gpui,
      gpui_layout,
      parts::{
         Boxed,
         Element,
      },
   },
   pick::Pick,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Copy {
   Inline,
   Simd,
   Called,
}

impl Copy {
   fn regs(self, isa: Isa) -> Option<(Reg, Reg)> {
      const RDI: Reg = 7;
      const RCX: Reg = 1;
      match isa {
         Isa::X86_64 { .. } if self != Self::Called => Some((RDI, RCX)),
         _ => Some((isa.arg(0)?, isa.arg(2)?)),
      }
   }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Clickable {
   pub element: Element,
   pub inner:   Boxed,
   pub tooltip: usize,
}

const TYPE_NAME: &[u8] = b"mana_gpui::components::clickable::Clickable";

pub fn clickable(ix: &CodeMap<'_>) -> Found<Clickable> {
   let named = ix.literal(TYPE_NAME);
   let into_any = named.iter().max_by_key(|func| func.callers().len());
   let into_any = into_any.ok_or("no code names the type Clickable")?;
   let placed = where_toolbar_goes(ix).or_else(|missed| {
      let mut missed = vec![missed];
      for copy in [Copy::Inline, Copy::Called, Copy::Simd] {
         match where_element_goes(ix, into_any, copy) {
            Ok(placed) => return Ok(placed),
            Err(err) => missed.push(err),
         }
      }
      Err(missed.join("; "))
   });
   let Placed { new, size, tooltip } = placed?;
   let (at, bytes) = block_inside(ix, &ix.func(new)?)
      .ok_or_else(|| format!("Clickable::new {new:#x} moves no Div into its value"))?;
   Ok(Clickable {
      element: Element {
         make:   new,
         finish: into_any.start,
         bytes:  size,
      },
      inner: Boxed { at, bytes },
      tooltip,
   })
}

struct Placed {
   new:     usize,
   size:    usize,
   tooltip: usize,
}

impl Placed {
   fn inside(self) -> Found<Self> {
      if self.tooltip < self.size {
         return Ok(self);
      }
      Err(format!(
         "a Clickable of {:#x} bytes has no tooltip placement at {:#x}",
         self.size, self.tooltip
      ))
   }
}

fn where_toolbar_goes(ix: &CodeMap<'_>) -> Found<Placed> {
   let toolbar = channel::toolbar_of_channel(ix)?;
   let button = ix.func(toolbar.button.make)?;
   let callees = button.calls().into_iter();
   let callees = callees.filter_map(|callee| ix.function(callee));
   let placements = std::iter::once(button)
      .chain(callees)
      .filter_map(|func| placement(ix.isa, &func, Copy::Inline));
   let Placement { new, tooltip, .. } = placements.single("tooltip placed by a toolbar button")?;
   let placed = Placed {
      new,
      size: toolbar.button.bytes,
      tooltip,
   };
   placed.inside()
}

fn where_element_goes(ix: &CodeMap<'_>, into_any: &Func<'_>, copy: Copy) -> Found<Placed> {
   let div = gpui_layout::all_shapes(ix, &gpui::gpui(ix)?)?.div.bytes;
   let simd = copy == Copy::Simd;
   let builds_clickable = |func: &Func<'_>| {
      let inner = if simd {
         block_inside(ix, func)
      } else {
         copy_inside(ix, func, copy)
      };
      let Some((inner, _)) = inner.filter(|&(_, size)| size == div) else {
         return false;
      };
      let unset = || bytes_left_out(ix, func, simd);
      names_by_text(ix, func) && unset().iter().any(|&byte| byte >= inner + div)
   };
   let users = into_any.callers().into_iter();
   let called = users.flat_map(|user| user.calls().into_iter().settled());
   let common = called.tally().into_iter();
   let functions = common.filter_map(|(times, callee)| Some((times, ix.function(callee)?)));
   let builders = functions
      .filter(|(_, func)| builds_clickable(func))
      .collect::<Vec<_>>();
   let none = || format!("nothing builds a Clickable for {:#x}", into_any.start);
   let (new, tooltip) = if simd {
      let mut missed = None;
      let mut tooltips = builders.iter().filter_map(|(_, new)| {
         match tooltip_behind(ix, new, copy) {
            Ok(tooltip) => Some((new.start, tooltip)),
            Err(err) => {
               missed.get_or_insert(err);
               None
            },
         }
      });
      let first = tooltips.next();
      first.ok_or_else(|| missed.unwrap_or_else(none))?
   } else {
      let most = builders.iter().max_by_key(|&&(times, _)| times);
      let (_, new) = most.ok_or_else(none)?;
      (new.start, tooltip_behind(ix, new, copy)?)
   };
   let size = copied_len(ix.isa, &into_any.plain_steps())
      .or_else(|| copied_len(ix.isa, &into_any.steps()))
      .ok_or_else(|| format!("{into_any:?} boxes no Clickable"))?;
   Placed { new, size, tooltip }.inside()
}

fn copied_len(isa: Isa, steps: &[Step]) -> Option<usize> {
   const NEAR: usize = 3;
   let len = isa.arg(2)?;
   let sets_len = |step: &Step| step.op.constant().filter(|&(reg, _)| reg == len);
   steps.iter().enumerate().find_map(|(at, step)| {
      let (_, size) = sets_len(step)?;
      let mut next = steps[at + 1..].iter().take(NEAR);
      let decides = next.find(|step| flow::calls(step) || sets_len(step).is_some())?;
      let size = usize::try_from(size).ok();
      size.filter(|_| flow::calls(decides))
   })
}

fn names_by_text(ix: &CodeMap<'_>, new: &Func<'_>) -> bool {
   let isa = ix.isa;
   let skipped = usize::from(isa.slot() == isa.arg(0));
   let (Some(name), Some(length)) = (isa.arg(skipped), isa.arg(skipped + 1)) else {
      return false;
   };
   if named_by_literal(ix, new, name, length) {
      return true;
   }
   let steps = new.plain_steps();
   [name, length].into_iter().all(|entry| {
      let mut read = false;
      flow::follow(isa, &steps, entry, |step, holds| {
         read |= match step.op {
            Op::Load { base, .. }
            | Op::LoadPair { base, .. }
            | Op::VecLoad { base, .. }
            | Op::LoadWidePair { base, .. } => holds(base),
            _ => false,
         };
      });
      !read
   })
}

fn named_by_literal(ix: &CodeMap<'_>, new: &Func<'_>, name: Reg, length: Reg) -> bool {
   const LONGEST: usize = 0x80;
   new.callers().iter().any(|caller| {
      let steps = caller.steps();
      steps
         .iter()
         .enumerate()
         .filter(|(_, step)| step.op == Op::Call(new.start))
         .any(|(at, _)| {
            let set = |reg: Reg| {
               steps[..at]
                  .iter()
                  .rev()
                  .take(12)
                  .take_while(|step| !flow::calls(step))
                  .find(|step| step.writes & 1 << reg != 0)
                  .map(|step| step.op)
            };
            let (Some(Op::Addr { target, .. }), Some(Op::Imm { value, .. })) =
               (set(name), set(length))
            else {
               return false;
            };
            usize::try_from(value)
               .ok()
               .filter(|len| (2..=LONGEST).contains(len))
               .and_then(|len| ix.image.read(target, len))
               .is_some_and(|text| text.iter().all(|byte| byte.is_ascii_graphic()))
         })
   })
}

fn tooltip_behind(ix: &CodeMap<'_>, new: &Func<'_>, copy: Copy) -> Found<usize> {
   const STUB: usize = 12;
   let unset = bytes_left_out(ix, new, copy == Copy::Simd);
   let stubs = new.callers().filter(|caller| {
      let steps = ix.outlined(caller.start, STUB).unwrap_or_default();
      steps
         .last()
         .is_some_and(|last| last.op == Op::Jump(new.start))
   });
   let enters = |called: usize| called == new.start || stubs.starts_with(called);
   let mut tooltips = BTreeMap::<usize, bool>::new();
   for caller in new.plain_callers() {
      let placed = placement(ix.isa, &caller, copy).filter(|placed| enters(placed.new));
      let placed = placed.map(|placed| (placed.tooltip, placed.constant));
      let stored = stores_after(ix.isa, &caller, enters).into_iter();
      let found = placed
         .into_iter()
         .chain(stored.map(|tooltip| (tooltip, true)));
      for (tooltip, constant) in found.filter(|(tooltip, _)| unset.contains(tooltip)) {
         *tooltips.entry(tooltip).or_default() |= constant;
      }
   }
   let constant = tooltips.iter().filter(|(_, constant)| **constant);
   let only = tooltips.keys().lone();
   only
      .or_else(|| constant.map(|(tooltip, _)| tooltip).lone())
      .copied()
      .ok_or_else(|| format!("callers of {new:?} place tooltips at {tooltips:x?}"))
}

fn stores_after(isa: Isa, func: &Func<'_>, enters: impl Fn(usize) -> bool) -> Vec<usize> {
   let Some(out) = isa.slot() else {
      return Vec::new();
   };
   let kept = |reg: Reg| isa.caller_saved() & 1 << reg == 0;
   let steps = func.steps();
   let mut found = Vec::new();
   for (at, step) in steps.iter().enumerate() {
      let Op::Call(called) = step.op else {
         continue;
      };
      if !enters(called) {
         continue;
      }
      let mut frame = None;
      let mut held = Vec::new();
      for step in steps[..at].iter().rev().take(12) {
         match step.op {
            Op::Offset { reg, base, disp } if reg == out => {
               frame = Some((base, disp));
               break;
            },
            Op::Move { dst, src } if dst == out && kept(src) => {
               held.push(src);
               break;
            },
            Op::Call(_) => break,
            _ => {},
         }
      }
      for step in steps[at + 1..].iter().take(4) {
         match step.op {
            Op::Call(_) => break,
            Op::Offset { reg, base, disp } if Some((base, disp)) == frame => held.push(reg),
            Op::Store {
               value,
               base,
               disp,
               size: 1,
            } if held.contains(&base) && (isa.is_zero(value) || matches!(value, Value::Imm(_))) => {
               if let Ok(field) = usize::try_from(disp)
                  && field > 0x100
               {
                  found.push(field);
               }
            },
            _ => {},
         }
      }
   }
   found
}

struct Placement {
   new:      usize,
   tooltip:  usize,
   constant: bool,
}

fn placement(isa: Isa, func: &Func<'_>, copy: Copy) -> Option<Placement> {
   const SMALLEST: isize = 0x100;
   const POINTED: usize = 4;
   const BUILT: usize = 12;
   let (to, len) = copy.regs(isa)?;
   let steps = func.steps();
   let before = |at: usize, count: usize| {
      let near = &steps[at.saturating_sub(count)..at];
      near.iter().rev().map(|step| step.op)
   };
   let pointed = |at: usize, wanted: Reg, by: isize| {
      before(at, POINTED).find_map(|op| {
         match op {
            Op::Offset { reg, base, disp } if reg == wanted => {
               Some(Place::byte(base, disp.checked_add(by)?))
            },
            _ => None,
         }
      })
   };
   steps.iter().enumerate().find_map(|(at, step)| {
      let (_, size) = step.op.constant().filter(|&(reg, _)| reg == len)?;
      let size = isize::try_from(size).ok().filter(|&size| size > SMALLEST)?;
      let vectors = isa == Isa::Aarch64 && copy == Copy::Simd;
      let behind = if isa == Isa::Aarch64 {
         let source = isa
            .arg(1)
            .filter(|_| vectors)
            .and_then(|from| pointed(at, from, size));
         [Some(pointed(at, to, size)?), source]
      } else {
         [None; 2]
      };
      let is_behind = |place: Place| {
         behind.contains(&Some(place))
            || isa != Isa::Aarch64 && (place.disp, place.size) == (size, 1)
      };
      let after = steps.iter().enumerate().skip(at + 1);
      let reach = if vectors { 32 } else { 8 };
      let (stored, value) = after.take(reach).find_map(|(at, step)| {
         let (value, place) = step.op.store()?;
         is_behind(place).then_some((at, value))
      })?;
      let constant = match value {
         Value::Imm(_) => true,
         Value::Reg(held) => {
            let mut between = steps[at + 1..stored].iter();
            isa.is_zero(value)
               || between.any(|step| step.op.constant().is_some_and(|(reg, _)| reg == held))
         },
      };
      Some(Placement {
         new: before(at, BUILT).find_map(Op::callee)?,
         tooltip: usize::try_from(size).ok()?,
         constant,
      })
   })
}

fn bytes_left_out(ix: &CodeMap<'_>, new: &Func<'_>, simd: bool) -> Vec<usize> {
   const UNSET: u8 = 0xFF;
   let mut numbers = HashMap::<Reg, u64>::new();
   let mut vectors = HashMap::<Reg, u64>::new();
   let mut shifts = HashMap::<Reg, isize>::new();
   let mut unset = Vec::new();
   for step in new.plain_steps() {
      let vector = step.op.vectors().map(|(_, _, place)| place);
      let place = step.op.store().map(|(_, place)| place).or(vector);
      let number = match step.op {
         Op::Store { value, .. } => {
            match value {
               Value::Imm(number) => Some(number),
               Value::Reg(reg) => numbers.get(&reg).copied(),
            }
         },
         Op::VecStore { value, size: 8, .. } if simd => vectors.get(&value).copied(),
         _ => None,
      };
      if let Some((number, place)) = number.zip(place) {
         let shift = shifts.get(&place.base).copied().unwrap_or(0);
         let start = place.disp.checked_add(shift);
         let start = start.and_then(|start| usize::try_from(start).ok());
         let bytes = number
            .to_le_bytes()
            .into_iter()
            .take(usize::from(place.size));
         let ones = bytes.enumerate().filter(|&(_, byte)| byte == UNSET);
         unset.extend(ones.filter_map(|(at, _)| start?.checked_add(at)));
      }
      match step.op {
         Op::Imm { reg, value } => {
            numbers.insert(reg, value);
         },
         Op::Offset { reg, base, disp } if base != ix.isa.sp() => {
            shifts.insert(reg, disp);
         },
         Op::VecGlobal { reg, target, size } => {
            vectors.remove(&reg);
            let global = ix.bytes(target).filter(|_| size == 8);
            vectors.extend(global.map(|bytes| (reg, u64::from_le_bytes(bytes))));
         },
         Op::VecLoad { reg, .. } => {
            vectors.remove(&reg);
         },
         Op::LoadWidePair { regs, .. } => vectors.retain(|reg, _| !regs.contains(reg)),
         Op::Call(_) | Op::Other => vectors.clear(),
         _ => {},
      }
   }
   unset
}

fn copy_inside(ix: &CodeMap<'_>, new: &Func<'_>, copy: Copy) -> Option<(usize, usize)> {
   const NEAR: usize = 4;
   let (to, len) = copy.regs(ix.isa)?;
   let steps = new.plain_steps();
   let targets = steps.iter().enumerate().filter_map(|(at, step)| {
      match step.op {
         Op::Offset { reg, disp, .. } if reg == to => Some((at, usize::try_from(disp).ok()?)),
         _ => None,
      }
   });
   let copies = targets.filter_map(|(at, inner)| {
      let next = steps[at + 1..].iter().take(NEAR);
      let mut lens = next.filter_map(|step| step.op.constant());
      let (_, size) = lens.find(|&(reg, _)| reg == len)?;
      Some((inner, usize::try_from(size).ok()?))
   });
   copies.max_by_key(|&(_, size)| size)
}

fn block_inside(ix: &CodeMap<'_>, new: &Func<'_>) -> Option<(usize, usize)> {
   copy_inside(ix, new, Copy::Inline)
      .or_else(|| copy_inside(ix, new, Copy::Called))
      .or_else(|| block_that_moves(ix.isa, &new.plain_steps()))
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Piece {
   to:       Reg,
   from:     Reg,
   distance: isize,
   at:       isize,
   size:     u8,
}

impl Piece {
   fn end(&self) -> isize {
      self.at + isize::from(self.size)
   }

   fn leads_to(&self, next: &Self) -> bool {
      let block = |piece: &Self| (piece.to, piece.from, piece.distance);
      block(self) == block(next) && self.end() == next.at
   }
}

fn block_that_moves(isa: Isa, steps: &[Step]) -> Option<(usize, usize)> {
   let mut moves = Moves::default();
   for step in steps {
      moves.pass(isa, step);
   }
   moves.pieces.sort_unstable();
   let runs = moves.pieces.chunk_by(Piece::leads_to);
   let blocks = runs.filter_map(|run| Some((run.first()?.at, run.last()?.end())));
   let (start, end) = blocks.rev().max_by_key(|(start, end)| end - start)?;
   Some((
      usize::try_from(start).ok()?,
      usize::try_from(end - start).ok()?,
   ))
}

#[derive(Default)]
struct Moves {
   pointers: HashMap<Reg, (Reg, isize)>,
   words:    HashMap<Reg, Place>,
   vectors:  HashMap<Reg, Place>,
   pieces:   Vec<Piece>,
}

impl Moves {
   fn origin(&self, place: Place) -> Place {
      let pointer = self.pointers.get(&place.base).copied();
      let (base, by) = pointer.unwrap_or((place.base, 0));
      Place {
         base,
         disp: place.disp.wrapping_add(by),
         ..place
      }
   }

   fn put(&mut self, isa: Isa, held: Option<Place>, into: Place) {
      let into = self.origin(into);
      let held = held.filter(|held| held.size == into.size && into.base != isa.sp());
      self.pieces.extend(held.map(|held| {
         Piece {
            to:       into.base,
            from:     held.base,
            distance: into.disp.wrapping_sub(held.disp),
            at:       into.disp,
            size:     into.size,
         }
      }));
   }

   fn pass(&mut self, isa: Isa, step: &Step) {
      self.words.retain(|&reg, _| !step.sets(reg));
      self.pointers.retain(|&reg, _| !step.sets(reg));
      match step.op {
         Op::Move { dst, src } => self.point(dst, src, 0),
         Op::Offset { reg, base, disp } => self.point(reg, base, disp),
         Op::Load { reg, size: 8, .. } => {
            let from = step.op.load().map(|(_, place)| (reg, self.origin(place)));
            self.words.extend(from);
         },
         Op::Store {
            value: Value::Reg(value),
            ..
         } => {
            if let Some((_, into)) = step.op.store() {
               self.put(isa, self.words.get(&value).copied(), into);
            }
         },
         Op::Call(_) => {
            let kept = |reg: Reg| isa.caller_saved() & 1 << reg == 0;
            self.words.retain(|&reg, _| kept(reg));
            self.pointers.retain(|&reg, _| kept(reg));
            self.vectors.clear();
         },
         Op::Other => self.vectors.clear(),
         _ => self.vector(isa, step.op),
      }
   }

   fn point(&mut self, reg: Reg, base: Reg, by: isize) {
      let Place { base, disp, .. } = self.origin(Place::word(base, by));
      self.pointers.insert(reg, (base, disp));
   }

   fn vector(&mut self, isa: Isa, op: Op) {
      let (regs, place) = match (op, op.vectors()) {
         (Op::VecLoad { reg, .. } | Op::VecStore { value: reg, .. }, Some((.., place))) => {
            ([Some(reg), None], place)
         },
         (
            Op::LoadWidePair { regs, .. } | Op::StoreWidePair { values: regs, .. },
            Some((.., place)),
         ) => (regs.map(Some), place),
         _ => return,
      };
      let stores = matches!(op, Op::VecStore { .. } | Op::StoreWidePair { .. });
      for (reg, place) in regs.into_iter().flatten().zip([place, place.next()]) {
         if stores {
            self.put(isa, self.vectors.get(&reg).copied(), place);
         } else {
            self.vectors.insert(reg, self.origin(place));
         }
      }
   }
}
