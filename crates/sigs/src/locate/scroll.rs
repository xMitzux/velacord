use std::{
   collections::HashMap,
   ops::Range,
};

use super::selectable::allocations;
use crate::{
   Found,
   index::{
      CodeMap,
      Func,
      Isa,
      Op,
      Place,
      Reg,
      RegSet,
      Step,
      Value,
      flow::Val,
   },
   locate::parts::Tag,
   pick::Pick,
};

const SHORT: usize = 0x100;
const SLOT_IN_CALL: usize = 5 * size_of::<usize>();
const LISTENERS: Range<isize> = 0x40..0x4000;

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct HandleOfScroll {
   pub make:    usize,
   pub go:      usize,
   pub cell:    OffsetCell,
   pub bounds:  usize,
   pub most:    usize,
   pub tracked: usize,
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct OffsetCell {
   pub at:     usize,
   pub borrow: usize,
   pub point:  usize,
}

#[derive(
   Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub enum PushToVec {
   Call(usize),
   Grow(usize),
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct MoveOfMouse {
   pub listeners: Listeners,
   pub point:     usize,
   pub held:      Tag<Option<u8>>,
   pub bounds:    usize,
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct Listeners {
   pub at:   usize,
   pub push: PushToVec,
}

fn x86(ix: &CodeMap<'_>) -> Found<()> {
   match ix.isa {
      Isa::X86_64 { .. } => Ok(()),
      _ => Err("only x86-64 copies show how scrolling works".to_owned()),
   }
}

pub fn handle_of_scroll(ix: &CodeMap<'_>) -> Found<HandleOfScroll> {
   x86(ix)?;
   let divs = ix.source("elements/div.rs");
   let clamps = divs.iter().filter_map(|func| shape_of_clamp(ix, func));
   let clamp = clamps.single("clamp_scroll_position")?;
   let short = divs.iter().filter(|func| func.size() <= SHORT);
   let setters = short.filter_map(|func| Some((func, shape_of_setter(ix, func, clamp.borrow)?)));
   let (setter, (disp, point)) = setters.single("ScrollHandle::set_offset")?;
   Ok(HandleOfScroll {
      make:    makes_handle(ix, disp)?,
      go:      setter.start,
      cell:    OffsetCell {
         at: disp,
         borrow: clamp.borrow,
         point,
      },
      bounds:  clamp.bounds,
      most:    clamp.max_offset,
      tracked: clamp.tracked,
   })
}

struct Clamp {
   borrow:     usize,
   bounds:     usize,
   max_offset: usize,
   tracked:    usize,
}

fn words_of(isa: Isa, steps: &[Step], owner: Reg) -> Vec<(usize, Reg, isize)> {
   let held = RegSet::along(isa, steps, owner);
   let loads = steps
      .iter()
      .zip(held)
      .enumerate()
      .filter_map(|(at, (step, held))| {
         let (into, from) = step.op.load()?;
         (from.size == 8 && held.has(from.base)).then_some((at, into, from.disp))
      });
   loads.collect()
}

fn shape_of_clamp(ix: &CodeMap<'_>, func: &Func<'_>) -> Option<Clamp> {
   let steps = func.steps();
   let mut fields = words_of(ix.isa, &steps, ix.isa.arg(0)?);
   fields.retain(|(.., disp)| LISTENERS.contains(disp));
   let (loaded, handle, tracked, borrow) = fields.iter().find_map(|&(at, reg, disp)| {
      let borrow = borrows_to_change(&steps[at + 1..], reg)?;
      Some((at, reg, disp, borrow))
   })?;
   let mut earlier = fields.iter().take_while(|&&(at, ..)| at < loaded);
   if earlier.all(|&(.., disp)| disp == tracked) {
      return None;
   }
   let mut writes = shifted_writes(ix, &steps[loaded..], handle);
   let floats = writes
      .iter()
      .filter(|write| write.vector && write.size == 4);
   let floats = floats.map(|write| write.at).collect::<Vec<_>>();
   let pairs = floats.iter().filter(|&&at| floats.contains(&(at + 4)));
   writes.extend(pairs.map(|&at| {
      Write {
         at,
         size: 8,
         vector: true,
      }
   }));
   let sized = |size: usize, vector: bool| {
      let sized = writes
         .iter()
         .filter(|write| write.size == size && write.at != borrow);
      let mut places = sized
         .filter(|write| write.vector || !vector)
         .map(|write| write.at)
         .collect::<Vec<_>>();
      places.dedup();
      usize::try_from(places.into_iter().lone()?).ok()
   };
   Some(Clamp {
      borrow:     usize::try_from(borrow).ok()?,
      bounds:     sized(16, false)?,
      max_offset: sized(8, true)?,
      tracked:    usize::try_from(tracked).ok()?,
   })
}

fn unborrowed(steps: &[Step], cell: Reg) -> impl Iterator<Item = (usize, isize)> {
   const REACH: usize = 8;
   let tests = steps.iter().take(REACH).enumerate();
   tests.filter_map(move |(at, step)| {
      let (place, value) = step.op.compares()?;
      let is_free = value == 0 && place == Place::word(cell, place.disp);
      is_free.then_some((at, place.disp))
   })
}

fn borrows_to_change(steps: &[Step], cell: Reg) -> Option<isize> {
   const REACH: usize = 16;
   unborrowed(steps, cell).find_map(|(at, flag)| {
      let claimed = (Value::Imm(u64::MAX), Place::word(cell, flag));
      let mut next = steps[at + 1..].iter().take(REACH);
      next
         .any(|step| step.op.store() == Some(claimed))
         .then_some(flag)
   })
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Write {
   at:     isize,
   size:   usize,
   vector: bool,
}

fn from_vector(ix: &CodeMap<'_>, step: &Step) -> bool {
   ix.x86(step).is_some_and(|insn| {
      let mut operands = 0..insn.op_count();
      operands.any(|op| insn.op_register(op).is_xmm())
   })
}

struct Offsets {
   sp:      Reg,
   regs:    HashMap<Reg, isize>,
   spilled: HashMap<isize, isize>,
}

impl Offsets {
   fn place(&self, place: Place) -> Option<isize> {
      Some(self.regs.get(&place.base)? + place.disp)
   }

   fn pass(&mut self, op: Op) {
      let held = |reg: Reg| self.regs.get(&reg).copied();
      let known = match op {
         Op::Move { dst, src } => Some(dst).zip(held(src)),
         Op::Offset { reg, base, disp } => Some(reg).zip(held(base).map(|at| at + disp)),
         Op::Load {
            reg,
            base,
            disp,
            size: 8,
         } if base == self.sp => Some(reg).zip(self.spilled.get(&disp).copied()),
         Op::Store {
            value: Value::Reg(value),
            base,
            disp,
            size: 8,
         } if base == self.sp => {
            self.spilled.extend(Some(disp).zip(held(value)));
            None
         },
         _ => None,
      };
      self.regs.extend(known);
   }
}

fn shifted_writes(ix: &CodeMap<'_>, steps: &[Step], base: Reg) -> Vec<Write> {
   let mut offsets = Offsets {
      sp:      ix.isa.sp(),
      regs:    HashMap::from([(base, 0)]),
      spilled: HashMap::new(),
   };
   let mut writes = Vec::new();
   let mut half = None;
   for step in steps {
      let vector = from_vector(ix, step);
      let touched = ix.touches(step).into_iter().filter(|touch| touch.writes);
      let here = touched
         .filter_map(|touch| {
            Some(Write {
               at: offsets.place(touch.place)?,
               size: usize::from(touch.place.size),
               vector,
            })
         })
         .collect::<Vec<_>>();
      offsets.pass(step.op);
      let low = half.take();
      match here[..] {
         [write] if write.size == 8 && low == Some(write.at - 8) => {
            writes.pop();
            writes.push(Write {
               at: write.at - 8,
               size: 16,
               vector,
            });
         },
         [write] if write.size == 8 => {
            writes.push(write);
            half = Some(write.at);
         },
         _ => writes.extend(here),
      }
   }
   writes.into_iter().settled()
}

fn shape_of_setter(ix: &CodeMap<'_>, func: &Func<'_>, borrow: usize) -> Option<(usize, usize)> {
   let borrow = isize::try_from(borrow).ok()?;
   let steps = func.steps();
   let words = words_of(ix.isa, &steps, ix.isa.arg(0)?);
   let &(_, handle, _) = words.iter().find(|&&(.., disp)| disp == 0)?;
   let mut loads = steps
      .iter()
      .enumerate()
      .filter_map(|(at, step)| Some((at, step.op.load()?)));
   let (at, (cell, field)) =
      loads.find(|(_, (_, from))| *from == Place::word(handle, from.disp) && from.disp > borrow)?;
   let tail = &steps[at + 1..];
   if !unborrowed(tail, cell).any(|(_, flag)| flag == borrow) {
      return None;
   }
   let mut floats = shifted_writes(ix, tail, cell);
   floats.retain(|write| write.size == 4 && write.at != borrow);
   floats.dedup_by_key(|write| write.at);
   match floats[..] {
      [x, y] if y.at == x.at + 4 => Some((field.field()?, usize::try_from(x.at).ok()?)),
      _ => None,
   }
}

fn makes_handle(ix: &CodeMap<'_>, disp: usize) -> Found<usize> {
   const HEAD: usize = 12;
   const CELLS: usize = 3;
   const LONGEST: usize = 4 * SHORT;
   let (align, field) = (ix.isa.takes(1)?, isize::try_from(disp));
   let field = field.map_err(|err| err.to_string())?;
   let aligns = |step: &Step| step.op.constant() == Some((align, 8));
   let makers = ix
      .heads(HEAD, |head| head.iter().any(aligns))
      .filter(|func| {
         func.size() <= LONGEST && allocations(func) >= CELLS && {
            let steps = func.steps();
            !uses_arguments(ix.isa, &steps) && stores_rc(ix, &steps, field)
         }
      });
   Ok(makers.one("ScrollHandle::new")?.start)
}

fn stores_rc(ix: &CodeMap<'_>, steps: &[Step], field: isize) -> bool {
   let calls = steps
      .iter()
      .enumerate()
      .filter(|(_, step)| step.op.callee().is_some());
   calls.map(|(at, _)| &steps[at + 1..]).any(|tail| {
      let held = RegSet::along(ix.isa, tail, ix.isa.ret());
      let stores = tail.iter().map(|step| step.op.store()).zip(held);
      let mut stores = stores.filter_map(|(store, held)| Some((store?, held)));
      let mut counted = stores.clone();
      let counts_one = |((value, into), held): ((Value, Place), RegSet)| {
         value == Value::Imm(1) && held.has(into.base) && into == Place::word(into.base, 0)
      };
      counted.any(counts_one)
         && stores
            .any(|((value, into), held)| held.holds(value) && into == Place::word(into.base, field))
   })
}

fn uses_arguments(isa: Isa, steps: &[Step]) -> bool {
   let args = isa.first_args::<4>();
   let entry = steps.iter().take_while(|step| step.op.callee().is_none());
   let mut read = entry.flat_map(|step| {
      let from = step.op.pointer().or_else(|| step.op.load());
      let (value, into) = step.op.store().unzip();
      let stored = value.and_then(|value| {
         match value {
            Value::Reg(reg) => Some(reg),
            Value::Imm(_) => None,
         }
      });
      let bases = [from.map(|(_, from)| from), into].map(|place| Some(place?.base));
      bases.into_iter().chain([stored]).flatten()
   });
   read.any(|reg| args.contains(&reg))
}

#[derive(Clone, Copy)]
struct Pushed {
   push:      usize,
   wrapper:   usize,
   listeners: isize,
}

impl Pushed {
   fn read(ix: &CodeMap<'_>, head: &[Step]) -> Option<Self> {
      let (vec, vtable) = (ix.isa.arg(0)?, ix.isa.arg(2)?);
      let ops = || head.iter().map(|step| step.op);
      let table = ops()
         .filter_map(Op::address)
         .find(|&(reg, _)| reg == vtable);
      Some(Self {
         listeners: ops().find_map(|op| listeners_in(op, vec))?,
         wrapper:   ix.code_at(table?.1 + SLOT_IN_CALL)?,
         push:      ops().find_map(Op::goes_to)?,
      })
   }
}

fn listeners_in(op: Op, vec: Reg) -> Option<isize> {
   match op {
      Op::Offset { reg, base, disp } if [reg, base] == [vec; 2] => Some(disp),
      _ => None,
   }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Dragged {
   hitbox_bounds:  usize,
   position:       usize,
   pressed_button: usize,
}

pub fn move_of_mouse(ix: &CodeMap<'_>) -> Found<MoveOfMouse> {
   const HEAD: usize = 8;
   x86(ix)?;
   let vec = ix.isa.takes(0)?;
   let opens = |step: &Step| {
      let listeners = listeners_in(step.op, vec);
      listeners.is_some_and(|field| LISTENERS.contains(&field))
   };
   let opening = ix.heads(HEAD, |head| {
      let body = ix.behind_frame(head).iter();
      body.take(2).any(opens)
   });
   let pushes = opening
      .iter()
      .filter_map(|func| Pushed::read(ix, &func.head(HEAD)));
   let mut pushes = pushes.collect::<Vec<_>>();
   let drags = pushes.iter().filter_map(|pushed| {
      let wrapper = ix.func(pushed.wrapper).ok()?;
      Some((pushed.listeners, wraps_drag(ix, &wrapper)?))
   });
   let drags = drags.settled();
   if drags.is_empty() {
      return inlined_move(ix);
   }
   let (listeners, dragged) = drags.into_iter().single("layout on_drag_move reads")?;
   pushes.retain(|pushed| pushed.listeners == listeners);
   let ranked = pushes.iter().map(|pushed| pushed.push).tally();
   let &(_, push) = ranked
      .first()
      .ok_or("nothing pushes a mouse-move listener")?;
   let known = pushes.iter().map(|pushed| pushed.wrapper);
   let wrappers = wrappers_it_pushes(ix, push, listeners).into_iter();
   let left = left_button(ix, &wrappers.chain(known).settled(), dragged)?;
   let left = if left.is_some() {
      left
   } else {
      let copies = copies_it_pushes(ix, push).into_iter();
      let wrappers = copies.flat_map(|copy| wrappers_it_pushes(ix, copy, listeners));
      left_button(ix, &wrappers.settled(), dragged)?
   };
   MoveOfMouse::new(listeners, PushToVec::Call(push), dragged, left)
}

impl MoveOfMouse {
   fn new(listeners: isize, push: PushToVec, dragged: Dragged, left: Option<u8>) -> Found<Self> {
      Ok(Self {
         listeners: Listeners {
            at: usize::try_from(listeners).map_err(|err| err.to_string())?,
            push,
         },
         point:     dragged.position,
         held:      Tag {
            at:    dragged.pressed_button,
            value: left,
         },
         bounds:    dragged.hitbox_bounds,
      })
   }
}

fn inlined_move(ix: &CodeMap<'_>) -> Found<MoveOfMouse> {
   const HEAD: usize = 48;
   let vec = ix.isa.takes(0)?;
   let grows = |steps: &[Step]| grown_list(steps, vec);
   let mut drags = Vec::new();
   let mut others = Vec::new();
   for func in ix
      .heads(HEAD, |head| {
         head.iter().any(|step| matches!(step.op, Op::Addr { .. })) && grows(head).is_some()
      })
      .iter()
   {
      let head = func.head(HEAD);
      let Some((listeners, grow)) = grows(&head) else {
         continue;
      };
      let wrappers = head.iter().filter_map(|step| {
         let (_, table) = step.op.address()?;
         ix.func(ix.code_at(table + SLOT_IN_CALL)?).ok()
      });
      for wrapper in wrappers {
         match wraps_drag(ix, &wrapper) {
            Some(layout) => drags.push((listeners, grow, layout, wrapper.start)),
            None => others.push((listeners, wrapper.start)),
         }
      }
   }
   let layouts = drags
      .iter()
      .map(|&(listeners, grow, layout, _)| (listeners, grow, layout));
   let (listeners, grow, dragged) = layouts.agreed("layout inlined on_drag_move reads")?;
   let wrappers = drags
      .into_iter()
      .map(|(.., wrapper)| wrapper)
      .chain(
         others
            .into_iter()
            .filter(|&(field, _)| field == listeners)
            .map(|(_, wrapper)| wrapper),
      )
      .settled();
   let push = pair_push(ix, grow);
   let push = push.ok_or_else(|| format!("{grow:#x} grows no list of pointer pairs"))?;
   let left = left_button(ix, &wrappers, dragged)?;
   MoveOfMouse::new(listeners, push, dragged, left)
}

pub(super) fn grown_list(steps: &[Step], vec: Reg) -> Option<(isize, usize)> {
   steps.windows(2).enumerate().find_map(|(at, pair)| {
      let (
         Op::Offset {
            reg,
            base,
            disp: listeners,
         },
         Op::Call(grow),
      ) = (pair[0].op, pair[1].op)
      else {
         return None;
      };
      (reg == vec
         && base != vec
         && LISTENERS.contains(&listeners)
         && steps[..at].iter().any(|step| {
            matches!(step.op, Op::Load { base: from, disp, size: 8, .. }
               if from == base && disp == listeners + 16)
         }))
      .then_some((listeners, grow))
   })
}

pub(crate) fn pair_push(ix: &CodeMap<'_>, grow: usize) -> Option<PushToVec> {
   const HEAD: usize = 24;
   const PAIR: u64 = 16;
   let vec = ix.isa.arg(0)?;
   let pushes = |func: &Func<'_>, grow: usize| func.size() <= SHORT && pushes_pair(ix, func, grow);
   let mut callers = ix.func(grow).ok()?.callers().into_iter();
   if let Some(push) = callers.find(|func| pushes(func, grow)) {
      return Some(PushToVec::Call(push.start));
   }
   let reads_len = |step: &Step| {
      let read = step.op.loads_word();
      read.is_some_and(|(_, from)| from.disp == 16 && from.base != ix.isa.sp())
   };
   let calls_with_len = |head: &[Step]| {
      let calls = head.iter().any(|step| step.op.callee().is_some());
      calls && head.iter().any(reads_len)
   };
   let others = ix.heads(HEAD, calls_with_len);
   let mut others = others.iter().filter(|func| {
      let is_push = |other| pushes(func, other) && grows_elements(ix, other, vec, PAIR);
      func.size() <= SHORT && matches!(func.calls()[..], [other] if is_push(other))
   });
   let push = others.next().map(|push| PushToVec::Call(push.start));
   push.or_else(|| grows_elements(ix, grow, vec, PAIR).then_some(PushToVec::Grow(grow)))
}

pub(super) fn grows_elements(ix: &CodeMap<'_>, grow: usize, vec: Reg, element: u64) -> bool {
   const HEAD: usize = 40;
   let Some(func) = ix.func(grow).ok().filter(|func| func.size() <= SHORT) else {
      return false;
   };
   let head = func.head(HEAD);
   let words = words_of(ix.isa, &head, vec);
   let reads_capacity = words.iter().any(|&(.., disp)| disp == 0);
   let sets = |wanted: u64| {
      head.iter().any(|step| {
         matches!(step.op, Op::Imm { value, .. } | Op::Store { value: Value::Imm(value), .. }
            if value == wanted)
      })
   };
   reads_capacity && sets(8) && sets(element)
}

fn pushes_pair(ix: &CodeMap<'_>, func: &Func<'_>, grow: usize) -> bool {
   use iced_x86::{
      Mnemonic,
      OpKind,
      Register,
   };
   let (Some(vec), Some(data), Some(vtable)) = (ix.isa.arg(0), ix.isa.arg(1), ix.isa.arg(2)) else {
      return false;
   };
   let steps = func.steps();
   let frame = RegSet::frame(ix.isa, &steps);
   let branches = steps
      .iter()
      .enumerate()
      .filter_map(|(at, step)| {
         match step.op {
            Op::Fork(target) | Op::Jump(target) => Some((at, target)),
            _ => None,
         }
      })
      .collect::<Vec<_>>();
   let called = steps.iter().position(|step| step.op == Op::Call(grow));
   let (&[(full, target)], Some(called)) = (branches.as_slice(), called) else {
      return false;
   };
   let resumes = steps[called + 1..]
      .iter()
      .take(2)
      .any(|step| step.at == target);
   if func.calls() != [grow] || full > called || !resumes {
      return false;
   }
   let held = [vec, data, vtable].map(|entry| RegSet::along(ix.isa, &steps, entry));
   let [vecs, datas, vtables] = held;
   let full = |register: Register| Reg::try_from(register.number()).unwrap_or(0);
   let (mut buffer, mut count, mut scaled) = (0_u32, 0_u32, 0_u32);
   let mut seen = [false; 3];
   for (at, step) in steps.iter().enumerate() {
      let Some(insn) = ix.x86(step) else {
         return false;
      };
      let writes = insn.op_count() > 0
         && insn.op0_kind() == OpKind::Memory
         && !matches!(
            insn.mnemonic(),
            Mnemonic::Cmp | Mnemonic::Test | Mnemonic::Push
         );
      let base = insn.memory_base();
      if writes && !(base.is_gpr64() && frame.has(full(base))) {
         let held = |sets: &[RegSet]| {
            let stored = insn.op1_register();
            stored.is_gpr64() && sets[at].has(full(stored))
         };
         let pair = base.is_gpr64()
            && insn.memory_index().is_gpr64()
            && insn.memory_index_scale() == 1
            && [(base, insn.memory_index()), (insn.memory_index(), base)]
               .into_iter()
               .any(|(pointer, index)| {
                  buffer & 1 << pointer.number() != 0 && scaled & 1 << index.number() != 0
               });
         match insn.memory_displacement64() {
            0 if pair && !seen[0] && held(&datas) => seen[0] = true,
            8 if pair && !seen[1] && held(&vtables) => seen[1] = true,
            16 if !seen[2]
               && insn.memory_index() == Register::None
               && base.is_gpr64()
               && vecs[at].has(full(base)) =>
            {
               seen[2] = true;
            },
            _ => return false,
         }
      }
      let (counted, shifted) = match step.op {
         Op::Move { src, .. } => (count & 1 << src != 0, scaled & 1 << src != 0),
         _ => (false, false),
      };
      let grown = insn.op0_kind() == OpKind::Register
         && insn.op0_register().is_gpr64()
         && insn.mnemonic() == Mnemonic::Shl
         && insn.op1_kind() == OpKind::Immediate8
         && insn.immediate8() == 4
         && count & 1 << insn.op0_register().number() != 0;
      for held in [&mut buffer, &mut count, &mut scaled] {
         *held &= !step.writes;
         if matches!(step.op, Op::Call(_)) {
            *held &= !ix.isa.caller_saved();
         }
      }
      match step.op {
         Op::Load {
            reg,
            base,
            disp,
            size: 8,
         } if vecs[at].has(base) => {
            match disp {
               8 => buffer |= 1 << reg,
               16 => count |= 1 << reg,
               _ => {},
            }
         },
         Op::Move { dst, .. } if counted => count |= 1 << dst,
         Op::Move { dst, .. } if shifted => scaled |= 1 << dst,
         _ if grown => scaled |= 1 << insn.op0_register().number(),
         _ => {},
      }
   }
   seen == [true; 3]
}

fn wraps_drag(ix: &CodeMap<'_>, wrapper: &Func<'_>) -> Option<Dragged> {
   const GETTER: usize = 0x20;
   let first = ix.isa.arg(0)?;
   let steps = wrapper.steps();
   let hitboxes = RegSet::along(ix.isa, &steps, ix.isa.arg(3)?);
   let events = RegSet::along(ix.isa, &steps, ix.isa.arg(1)?);
   let reads = |step: &Step| {
      let touched = ix.touches(step).into_iter().filter(|touch| !touch.writes);
      touched.filter_map(|touch| Some((touch.place.base, touch.place.field()?, touch.place.size)))
   };
   let (mut bounds, mut bytes, mut floats) = (Vec::new(), Vec::new(), Vec::new());
   let mut half = None::<usize>;
   for (step, (hit_area, event)) in steps.iter().zip(hitboxes.into_iter().zip(events)) {
      let low = half.take();
      for (base, at, size) in reads(step) {
         match size {
            16 if hit_area.has(base) => bounds.push(at),
            8 if hit_area.has(base) => {
               match low.filter(|low| low + 8 == at) {
                  Some(low) => bounds.push(low),
                  None => half = Some(at),
               }
            },
            1 if event.has(base) => bytes.push(at),
            4 | 8 if event.has(base) => floats.push(at),
            _ => {},
         }
      }
      let getter = step
         .op
         .callee()
         .filter(|_| event.has(first))
         .and_then(|callee| ix.func(callee).ok());
      if let Some(getter) = getter.filter(|getter| getter.size() <= GETTER) {
         let steps = getter.steps();
         let read = steps.iter().flat_map(reads);
         let read = read.filter(|&(base, _, size)| base == first && size == 4);
         floats.extend(read.map(|(_, at, _)| at));
      }
   }
   let pressed_button = *bytes.first()?;
   let before = floats.into_iter().filter(|&at| at < pressed_button);
   Some(Dragged {
      hitbox_bounds: bounds.into_iter().settled().into_iter().lone()?,
      position: before.min()?,
      pressed_button,
   })
}

fn field_behind(steps: &[Step], mut reg: Reg) -> Option<isize> {
   for step in steps.iter().rev() {
      match step.op {
         Op::Offset {
            reg: into, disp, ..
         } if into == reg => return Some(disp),
         Op::Move { dst, src } if dst == reg => reg = src,
         _ if step.sets(reg) => return None,
         _ => {},
      }
   }
   None
}

fn wrappers_it_pushes(ix: &CodeMap<'_>, push: usize, listeners: isize) -> Vec<usize> {
   const REACH: usize = 12;
   let (Some(vec), Ok(push)) = (ix.isa.arg(0), ix.func(push)) else {
      return Vec::new();
   };
   let mut wrappers = Vec::new();
   for parent in push.callers() {
      let body = parent.body();
      let calls = body
         .lines()
         .filter(|line| line.op().goes_to() == Some(push.start));
      wrappers.extend(calls.filter_map(|call| {
         let Val::Addr(table) = call.arg(2) else {
            return None;
         };
         let near = &body.steps[call.at.saturating_sub(REACH)..call.at];
         let is_listener = field_behind(near, vec) == Some(listeners);
         ix.code_at(table + SLOT_IN_CALL).filter(|_| is_listener)
      }));
   }
   wrappers
}

fn copies_it_pushes(ix: &CodeMap<'_>, push: usize) -> Vec<usize> {
   let twins = ix.func(push).and_then(|push| {
      let (size, calls) = (push.size(), push.calls());
      let users = push.call(0)?.callers();
      Ok(users.filter(|user| user.size() == size && user.calls() == calls))
   });
   twins.map_or_else(|_| Vec::new(), |twins| twins.starts())
}

fn left_button(ix: &CodeMap<'_>, wrappers: &[usize], dragged: Dragged) -> Found<Option<u8>> {
   const NONE: u64 = 0xFF;
   let event = ix.isa.takes(1)?;
   let wrappers = wrappers.iter().filter_map(|&wrapper| ix.func(wrapper).ok());
   let compared = wrappers.flat_map(|wrapper| {
      let steps = wrapper.steps();
      let events = RegSet::along(ix.isa, &steps, event);
      let tests = steps
         .iter()
         .map(|step| step.op.compares())
         .zip(events)
         .filter_map(|(test, event)| {
            let (place, value) = test?;
            let is_button = event.has(place.base)
               && place.size == 1
               && place.field() == Some(dragged.pressed_button);
            Some(value).filter(|&value| is_button && value != NONE)
         });
      tests.collect::<Vec<_>>()
   });
   let compared = compared.collect::<Vec<_>>();
   if compared.is_empty() {
      return Ok(None);
   }
   let left = compared
      .into_iter()
      .leading("button that drag wrappers compare", 1)?;
   u8::try_from(left).map(Some).map_err(|err| err.to_string())
}
