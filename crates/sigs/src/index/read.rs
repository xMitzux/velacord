use std::collections::{
   HashMap,
   HashSet,
   VecDeque,
};

use phoenix_hook::{
   arm64::Insn,
   image::WORD,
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
      Reg,
      Step,
      Value,
      flow::{
         self,
         HeldRegs,
         Val,
      },
   },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
   pub base: Reg,
   pub disp: isize,
   pub size: u8,
}

impl Place {
   #[must_use]
   pub const fn word(base: Reg, disp: isize) -> Self {
      Self {
         base,
         disp,
         size: 8,
      }
   }

   #[must_use]
   pub const fn byte(base: Reg, disp: isize) -> Self {
      Self {
         base,
         disp,
         size: 1,
      }
   }

   #[must_use]
   pub const fn next(self) -> Self {
      Self {
         disp: self.disp + self.size as isize,
         ..self
      }
   }

   #[must_use]
   pub fn field(self) -> Option<usize> {
      usize::try_from(self.disp).ok()
   }
}

#[derive(Clone, Copy, Debug)]
pub struct Lane {
   pub reg:    Reg,
   pub place:  Place,
   pub writes: bool,
}

impl Op {
   #[must_use]
   pub const fn callee(self) -> Option<usize> {
      if let Self::Call(callee) = self {
         Some(callee)
      } else {
         None
      }
   }

   #[must_use]
   pub const fn goes_to(self) -> Option<usize> {
      if let Self::Call(target) | Self::Jump(target) = self {
         Some(target)
      } else {
         None
      }
   }

   #[must_use]
   pub const fn address(self) -> Option<(Reg, usize)> {
      if let Self::Addr { reg, target } = self {
         Some((reg, target))
      } else {
         None
      }
   }

   #[must_use]
   pub const fn names(self) -> Option<usize> {
      if let Self::Addr { target, .. } | Self::Global { target, .. } = self {
         Some(target)
      } else {
         None
      }
   }

   #[must_use]
   pub const fn reads_global(self) -> Option<usize> {
      match self {
         Self::Global {
            target,
            store: false,
         } => Some(target),
         _ => None,
      }
   }

   #[must_use]
   pub const fn constant(self) -> Option<(Reg, u64)> {
      if let Self::Imm { reg, value } = self {
         Some((reg, value))
      } else {
         None
      }
   }

   #[must_use]
   pub const fn load(self) -> Option<(Reg, Place)> {
      match self {
         Self::Load {
            reg,
            base,
            disp,
            size,
         } => Some((reg, Place { base, disp, size })),
         _ => None,
      }
   }

   #[must_use]
   pub const fn moves(self) -> Option<(Reg, Reg)> {
      match self {
         Self::Move { dst, src } => Some((dst, src)),
         _ => None,
      }
   }

   #[must_use]
   pub const fn offset(self) -> Option<(Reg, Place)> {
      match self {
         Self::Offset { reg, base, disp } => Some((reg, Place::word(base, disp))),
         _ => None,
      }
   }

   #[must_use]
   pub fn pointer(self) -> Option<(Reg, Place)> {
      let copied = |(dst, src)| (dst, Place::word(src, 0));
      self.offset().or_else(|| self.moves().map(copied))
   }

   #[must_use]
   pub const fn store(self) -> Option<(Value, Place)> {
      match self {
         Self::Store {
            value,
            base,
            disp,
            size,
         } => Some((value, Place { base, disp, size })),
         _ => None,
      }
   }

   #[must_use]
   pub const fn reads(self) -> Option<Place> {
      match self {
         Self::Load {
            base, disp, size, ..
         }
         | Self::CmpMem {
            base, disp, size, ..
         }
         | Self::TestMem {
            base, disp, size, ..
         } => Some(Place { base, disp, size }),
         _ => None,
      }
   }

   #[must_use]
   pub fn loads_word(self) -> Option<(Reg, Place)> {
      self.load().filter(|(_, from)| from.size == 8)
   }

   #[must_use]
   pub fn stores_word(self) -> Option<(Reg, Place)> {
      match self.store()? {
         (Value::Reg(value), into) if into.size == 8 => Some((value, into)),
         _ => None,
      }
   }

   #[must_use]
   pub const fn compares(self) -> Option<(Place, u64)> {
      match self {
         Self::CmpMem {
            base,
            disp,
            size,
            value,
         } => Some((Place { base, disp, size }, value)),
         _ => None,
      }
   }

   pub fn loads(self) -> impl Iterator<Item = (Reg, Place)> + Clone {
      let pair = match self {
         Self::LoadPair {
            regs: [first, second],
            base,
            disp,
            size,
         } => {
            let place = Place { base, disp, size };
            [Some((first, place)), Some((second, place.next()))]
         },
         _ => [self.load(), None],
      };
      pair.into_iter().flatten()
   }

   pub fn stores(self) -> impl Iterator<Item = (Value, Place)> + Clone {
      let pair = match self {
         Self::StorePair {
            values: [first, second],
            base,
            disp,
            size,
         } => {
            let place = Place { base, disp, size };
            [
               Some((Value::Reg(first), place)),
               Some((Value::Reg(second), place.next())),
            ]
         },
         _ => [self.store(), None],
      };
      pair.into_iter().flatten()
   }

   #[must_use]
   pub const fn base(self) -> Option<Reg> {
      match self {
         Self::Offset { base, .. }
         | Self::Load { base, .. }
         | Self::LoadAt { base, .. }
         | Self::Store { base, .. }
         | Self::LoadPair { base, .. }
         | Self::StorePair { base, .. }
         | Self::VecLoad { base, .. }
         | Self::VecStore { base, .. }
         | Self::LoadWidePair { base, .. }
         | Self::StoreWidePair { base, .. }
         | Self::CmpMem { base, .. }
         | Self::TestMem { base, .. }
         | Self::Atomic { base, .. } => Some(base),
         _ => None,
      }
   }

   pub fn lanes(self) -> impl Iterator<Item = Lane> + Clone {
      let (regs, place) = match self {
         Self::VecLoad {
            reg,
            base,
            disp,
            size,
         }
         | Self::VecStore {
            value: reg,
            base,
            disp,
            size,
         } => ([Some(reg), None], Place { base, disp, size }),
         Self::LoadWidePair {
            regs,
            base,
            disp,
            size,
         }
         | Self::StoreWidePair {
            values: regs,
            base,
            disp,
            size,
         } => (regs.map(Some), Place { base, disp, size }),
         _ => ([None; 2], Place::byte(0, 0)),
      };
      let writes = matches!(self, Self::VecStore { .. } | Self::StoreWidePair { .. });
      let places = [place, place.next()].into_iter();
      let lanes = regs.into_iter().zip(places);
      lanes.filter_map(move |(reg, place)| {
         Some(Lane {
            reg: reg?,
            place,
            writes,
         })
      })
   }

   #[must_use]
   pub fn vectors(self) -> Option<(bool, u8, Place)> {
      let mut lanes = self.lanes();
      let first = lanes.next()?;
      let count = if lanes.next().is_some() { 2 } else { 1 };
      Some((first.writes, count, first.place))
   }

   #[must_use]
   pub const fn is_branch(self) -> bool {
      matches!(self, Self::Fork(_))
   }
}

impl Step {
   #[must_use]
   pub const fn sets(&self, reg: Reg) -> bool {
      self.writes & 1 << reg != 0
   }

   #[must_use]
   pub const fn keeps(&self, isa: Isa, reg: Reg) -> bool {
      let survives = !flow::calls(self) || isa.caller_saved() & 1 << reg == 0;
      survives && !self.sets(reg)
   }

   #[must_use]
   pub const fn end(&self) -> usize {
      self.at + self.len as usize
   }

   #[must_use]
   pub const fn skips_on_zero(&self, reg: Reg) -> bool {
      matches!(
         self.native,
         Native::Arm64(
            Insn::Cbz { rt, nonzero: false, .. } | Insn::Tbz { rt, bit: 0, nonzero: false, .. }
         ) if rt == reg
      )
   }
}

const PUSHED: isize = WORD.cast_signed();

impl Isa {
   pub fn takes(self, index: usize) -> Found<Reg> {
      self
         .arg(index)
         .ok_or_else(|| format!("argument {index} isn't passed in a register"))
   }

   pub fn takes_after_slot(self, index: usize) -> Found<Reg> {
      self
         .slot_arg(index)
         .ok_or_else(|| format!("no register for argument {index} behind the return slot"))
   }

   #[must_use]
   pub const fn pushed_by_call(self) -> isize {
      match self {
         Self::X86_64 { .. } => 8,
         Self::Aarch64 => 0,
      }
   }

   const fn homes(self) -> isize {
      match self {
         Self::X86_64 { win64: true } => 4,
         _ => 0,
      }
   }

   #[must_use]
   pub fn arg_regs(self) -> usize {
      (0..32)
         .take_while(|&index| self.arg(index).is_some())
         .count()
   }

   #[must_use]
   pub fn position(self, reg: Reg) -> Option<usize> {
      (0..self.arg_regs()).find(|&index| self.arg(index) == Some(reg))
   }

   #[must_use]
   pub fn spill_slot(self, index: usize) -> Option<isize> {
      let spilled = index.checked_sub(self.arg_regs())?;
      let spilled = isize::try_from(spilled).ok()?;
      Some((self.homes() + spilled) * PUSHED)
   }

   #[must_use]
   pub fn spilled_at(self, slot: isize) -> Option<usize> {
      let above = slot - self.homes() * PUSHED;
      let spilled = usize::try_from(above / PUSHED).ok()?;
      (above >= 0 && above % PUSHED == 0).then(|| self.arg_regs() + spilled)
   }

   pub fn returns_through(self) -> Found<Reg> {
      self
         .slot()
         .ok_or_else(|| "results aren't handed back in a register".to_owned())
   }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RegSet(u32);

impl RegSet {
   #[must_use]
   pub const fn of(reg: Reg) -> Self {
      Self(1 << reg)
   }

   #[must_use]
   pub const fn has(self, reg: Reg) -> bool {
      self.0 & 1 << reg != 0
   }

   #[must_use]
   pub const fn holds(self, value: Value) -> bool {
      matches!(value, Value::Reg(reg) if self.has(reg))
   }

   pub const fn add(&mut self, reg: Reg) {
      self.0 |= 1 << reg;
   }

   pub const fn remove(&mut self, reg: Reg) {
      self.0 &= !(1 << reg);
   }

   pub const fn forget(&mut self, lost: u32) {
      self.0 &= !lost;
   }

   pub const fn join(&mut self, other: Self) {
      self.0 |= other.0;
   }

   #[must_use]
   pub fn along(isa: Isa, steps: &[Step], entry: Reg) -> Vec<Self> {
      let mut sets = Vec::with_capacity(steps.len());
      flow::follow(isa, steps, entry, |_, holds| {
         let held = (0..32).filter(|&reg| holds(reg));
         sets.push(Self(held.fold(0, |set, reg| set | 1 << reg)));
      });
      sets
   }

   pub const fn lose(&mut self, isa: Isa, step: &Step) {
      self.forget(step.writes);
      if flow::calls(step) {
         self.forget(isa.caller_saved());
      }
   }

   #[must_use]
   pub fn frame(isa: Isa, steps: &[Step]) -> Self {
      const PROLOGUE: usize = 16;
      let sp = isa.sp();
      let mut frame = Self::of(sp);
      for step in steps.iter().take(PROLOGUE) {
         match step.op {
            Op::Offset { reg, base, .. } if base == sp => frame.add(reg),
            Op::Move { dst, src } if src == sp => frame.add(dst),
            _ => {},
         }
      }
      frame
   }

   pub const fn pass(&mut self, isa: Isa, step: &Step) {
      let before = *self;
      self.lose(isa, step);
      if let Op::Move { dst, src } = step.op
         && before.has(src)
      {
         self.add(dst);
      }
   }
}

#[must_use]
pub fn newest_write(steps: &[Step], reg: Reg) -> Option<usize> {
   steps.iter().rposition(|step| step.sets(reg))
}

pub fn compared<'s>(next: impl IntoIterator<Item = &'s Step>, reg: Reg) -> Option<u64> {
   next.into_iter().find_map(|step| {
      match step.op {
         Op::Cmp { reg: tested, value } if tested == reg => Some(value),
         _ => None,
      }
   })
}

#[must_use]
pub fn passes(isa: Isa, steps: &[Step], from: Reg, callee: usize, into: Reg) -> bool {
   let mut held = steps.iter().zip(RegSet::along(isa, steps, from));
   held.any(|(step, held)| step.op == Op::Call(callee) && held.has(into))
}

pub struct Body {
   isa:       Isa,
   pub steps: Vec<Step>,
   pub regs:  Vec<HeldRegs>,
}

impl Body {
   #[must_use]
   pub fn new(ix: &CodeMap<'_>, steps: Vec<Step>) -> Self {
      let mut regs = Vec::with_capacity(steps.len());
      flow::walk(ix.isa, &steps, |_, _, before| regs.push(*before));
      Self {
         isa: ix.isa,
         steps,
         regs,
      }
   }

   #[must_use]
   pub fn given(ix: &CodeMap<'_>, mut steps: Vec<Step>, given: &[(Reg, isize)]) -> Self {
      for step in &mut steps {
         if let Some(reg) = ix.incremented(step) {
            step.op = Op::Offset {
               reg,
               base: reg,
               disp: 1,
            };
         }
      }
      let mut regs = Vec::with_capacity(steps.len());
      flow::walk_given(ix.isa, &steps, given, |_, _, before| regs.push(*before));
      Self {
         isa: ix.isa,
         steps,
         regs,
      }
   }

   #[must_use]
   pub fn line(&self, at: usize) -> Option<Line<'_>> {
      let (step, regs) = (self.steps.get(at)?, self.regs.get(at)?);
      Some(Line {
         isa: self.isa,
         at,
         step,
         regs,
      })
   }

   pub fn lines(&self) -> impl DoubleEndedIterator<Item = Line<'_>> + ExactSizeIterator + Clone {
      let pairs = self.steps.iter().zip(&self.regs).enumerate();
      pairs.map(|(at, (step, regs))| {
         Line {
            isa: self.isa,
            at,
            step,
            regs,
         }
      })
   }

   pub fn after(&self, at: usize) -> impl Iterator<Item = Line<'_>> + Clone {
      self.lines().skip(at + 1)
   }

   pub fn calls(&self) -> impl Iterator<Item = (Line<'_>, usize)> {
      self
         .lines()
         .filter_map(|line| Some((line, line.op().callee()?)))
   }

   pub fn calls_to(&self, callee: usize) -> impl Iterator<Item = Line<'_>> {
      let calls = self.calls();
      calls.filter_map(move |(line, target)| (target == callee).then_some(line))
   }

   #[must_use]
   pub fn call_behind(&self, before: usize, mut reg: Reg) -> Option<Line<'_>> {
      let mut spilled = None::<isize>;
      for line in self.lines().take(before).rev() {
         if let Some(slot) = spilled {
            let mut stores = line.op().stores();
            match stores.find(|&(_, place)| line.on_stack(place) == Some(slot)) {
               Some((Value::Reg(from), _)) => (reg, spilled) = (from, None),
               Some((Value::Imm(_), _)) => return None,
               None => {},
            }
         } else if flow::calls(line.step) && reg == self.isa.ret() {
            return Some(line);
         } else if !line.step.keeps(self.isa, reg) {
            if let Op::Move { dst, src } = line.op()
               && dst == reg
            {
               reg = src;
               continue;
            }
            let (_, place) = line.op().loads().find(|&(into, _)| into == reg)?;
            spilled = Some(line.on_stack(place)?);
         }
      }
      None
   }

   #[must_use]
   pub fn resolved(&self, mut before: usize, mut value: Val) -> Val {
      const WORD: u8 = 8;
      const HOPS: usize = 4;
      for _ in 0..HOPS {
         let Val::Parked { slot, shift_by } = value else {
            return value;
         };
         let lines = self.lines().take(before).rev();
         let mut stores = lines.flat_map(|line| {
            let words = line.op().stores().filter(|(_, place)| place.size == WORD);
            words.filter_map(move |(value, place)| {
               let Val::Stack(base) = line.reg(place.base) else {
                  return None;
               };
               Some((base + place.disp, line.at, line.value(value)))
            })
         });
         let Some((_, at, held)) = stores.find(|&(to, ..)| to == slot) else {
            return Val::Unknown;
         };
         (before, value) = (at, held.offset(shift_by));
      }
      Val::Unknown
   }

   pub fn copies(&self, ix: &CodeMap<'_>) -> impl Iterator<Item = BlockCopy> {
      self.lines().filter_map(|line| line.copies(ix))
   }

   #[must_use]
   pub fn passed(&self, at: usize, index: usize) -> Val {
      let Some(slot) = self.isa.spill_slot(index) else {
         return self.line(at).map_or(Val::Unknown, |line| line.arg(index));
      };
      let spill = (self.isa.sp(), slot);
      let before = self.lines().take(at).rev();
      let before = before.take_while(|line| !flow::calls(line.step));
      let mut stored = before.flat_map(|line| {
         let words = line.op().stores();
         words.map(move |(value, place)| (line.value(value), (place.base, place.disp)))
      });
      let passed = stored.find(|&(_, place)| place == spill);
      passed.map_or(Val::Unknown, |(value, _)| value)
   }

   #[must_use]
   pub fn from_given(&self) -> Vec<Option<isize>> {
      const WORD: u8 = 8;
      let mut spills = HashMap::<isize, isize>::new();
      let lines = self.lines().map(|line| {
         let held = |value: Val| {
            match value {
               Val::Parked { slot, shift_by } => spills.get(&slot).map(|at| at + shift_by),
               _ => value.given(),
            }
         };
         let base = line.op().base().and_then(|base| held(line.reg(base)));
         let stores = line.op().stores().filter_map(|(value, place)| {
            let value = held(line.value(value)).filter(|_| place.size == WORD);
            Some((line.on_stack(place)?, value))
         });
         let stores = stores.collect::<Vec<_>>();
         for (slot, value) in stores {
            match value {
               Some(at) => spills.insert(slot, at),
               None => spills.remove(&slot),
            };
         }
         base
      });
      lines.collect()
   }

   #[must_use]
   pub fn find(&self, site: usize) -> Option<usize> {
      self.steps.iter().position(|step| step.at == site)
   }

   #[must_use]
   pub fn loading(&self, address: usize) -> Option<usize> {
      let loads = |step: &Step| {
         step
            .op
            .address()
            .is_some_and(|(_, target)| target == address)
      };
      self.steps.iter().position(loads)
   }
}

#[derive(Clone, Copy)]
pub struct Line<'b> {
   isa:      Isa,
   pub at:   usize,
   pub step: &'b Step,
   pub regs: &'b HeldRegs,
}

#[derive(Clone, Copy, Debug)]
pub struct BlockCopy {
   pub at:   usize,
   pub to:   Val,
   pub from: Val,
   pub len:  usize,
}

impl Line<'_> {
   #[must_use]
   pub fn copies(&self, ix: &CodeMap<'_>) -> Option<BlockCopy> {
      use phoenix_hook::image::Format;
      const RDI_RSI_RCX: [Reg; 3] = [7, 6, 1];
      let step = self.step;
      let [to, from, len] = if ix.repeats_movsb(step) {
         RDI_RSI_RCX
      } else {
         let leaves = flow::calls(step)
            || matches!(step.op, Op::Jump(_))
            || matches!(step.native, Native::Arm64(Insn::Br { .. }));
         let named = ix.image.format == Format::Pe && ix.isa == Isa::Aarch64;
         let other = step
            .op
            .goes_to()
            .is_some_and(|callee| named && !ix.copies_a_block(callee));
         if !leaves || other {
            return None;
         }
         [ix.isa.arg(0)?, ix.isa.arg(1)?, ix.isa.arg(2)?]
      };
      let Val::Imm(len) = self.reg(len) else {
         return None;
      };
      Some(BlockCopy {
         at:   self.at,
         to:   self.reg(to),
         from: self.reg(from),
         len:  usize::try_from(len).ok()?,
      })
   }

   #[must_use]
   pub const fn op(&self) -> Op {
      self.step.op
   }

   #[must_use]
   pub fn reg(&self, reg: Reg) -> Val {
      self.regs[usize::from(reg)]
   }

   #[must_use]
   pub fn arg(&self, index: usize) -> Val {
      self
         .isa
         .arg(index)
         .map_or(Val::Unknown, |reg| self.reg(reg))
   }

   #[must_use]
   pub fn slot(&self) -> Val {
      self.isa.slot().map_or(Val::Unknown, |reg| self.reg(reg))
   }

   #[must_use]
   pub fn after_slot(&self, index: usize) -> Val {
      self
         .isa
         .slot_arg(index)
         .map_or(Val::Unknown, |reg| self.reg(reg))
   }

   #[must_use]
   pub fn value(&self, value: Value) -> Val {
      match value {
         Value::Imm(imm) => Val::Imm(imm),
         Value::Reg(_) if self.isa.is_zero(value) => Val::Imm(0),
         Value::Reg(reg) => self.reg(reg),
      }
   }

   #[must_use]
   pub fn number(&self, value: Value) -> Option<u64> {
      if let Val::Imm(imm) = self.value(value) {
         Some(imm)
      } else {
         None
      }
   }

   #[must_use]
   pub fn away_from_stack(&self, base: Reg) -> bool {
      base != self.isa.sp() && !matches!(self.reg(base), Val::Stack(_))
   }

   #[must_use]
   pub fn on_stack(&self, place: Place) -> Option<isize> {
      self.reg(place.base).stack().map(|at| at + place.disp)
   }

   #[must_use]
   pub fn in_given(&self, place: Place) -> Option<isize> {
      self.reg(place.base).given().map(|at| at + place.disp)
   }
}

impl<'ix> Func<'ix> {
   #[must_use]
   pub const fn index(&self) -> &'ix CodeMap<'ix> {
      self.ix
   }

   #[must_use]
   pub fn body(&self) -> Body {
      Body::new(self.ix, self.steps())
   }

   #[must_use]
   pub fn flat_body(&self) -> Body {
      Body::new(self.ix, self.plain_steps())
   }

   #[must_use]
   pub fn until_ret(&self) -> Option<Vec<Step>> {
      let mut steps = self.plain_steps();
      let end = steps.iter().position(|step| step.op == Op::Ret)?;
      steps.truncate(end);
      Some(steps)
   }

   #[must_use]
   pub fn insns(&self) -> Vec<iced_x86::Instruction> {
      let code = self.ix.image.read(self.start, self.size());
      let start = self.start as u64;
      let code = code.map(|code| {
         iced_x86::Decoder::with_ip(64, code, start, iced_x86::DecoderOptions::NONE).into_iter()
      });
      code.into_iter().flatten().collect()
   }

   #[must_use]
   pub fn has(&self, wanted: impl Fn(Op) -> bool) -> bool {
      self.steps().iter().any(|step| wanted(step.op))
   }
}

#[derive(Clone, Copy, Debug)]
pub struct Touch {
   pub place:  Place,
   pub writes: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct Vtable {
   pub drop:  usize,
   pub size:  usize,
   pub align: usize,
}

impl CodeMap<'_> {
   #[must_use]
   pub fn vtable(&self, at: usize) -> Option<Vtable> {
      let word = |disp: usize| self.image.one_word_from(at.checked_add(disp)?);
      let [drop, size, align] = [0, 8, 16].map(word);
      let table = Vtable {
         drop:  drop?,
         size:  size?,
         align: align?,
      };
      table.align.is_power_of_two().then_some(table)
   }

   #[must_use]
   pub fn code_at(&self, slot: usize) -> Option<usize> {
      self
         .image
         .one_word_from(slot)
         .filter(|&target| self.image.is_made_of_code(target))
   }

   #[must_use]
   pub fn bytes<const N: usize>(&self, at: usize) -> Option<[u8; N]> {
      self.image.read(at, N)?.try_into().ok()
   }

   #[must_use]
   pub fn float(&self, at: usize) -> Option<f32> {
      self.bytes(at).map(f32::from_le_bytes)
   }

   #[must_use]
   pub fn double(&self, at: usize) -> Option<f64> {
      self.bytes(at).map(f64::from_le_bytes)
   }

   #[must_use]
   pub fn past_thunk(&self, target: usize) -> usize {
      const PUSH_RBP: [u8; 1] = [0x55];
      const POP_RBP: [u8; 1] = [0x5D];
      const FRAME: Op = Op::Move { dst: 5, src: 4 };
      let Ok(func) = self.func(target) else {
         return target;
      };
      let head = func.head(4);
      let jump = match &head[..] {
         [push, frame, rest @ ..] if frame.op == FRAME && self.bytes(push.at) == Some(PUSH_RBP) => {
            match rest {
               [pop, jump] if self.bytes(pop.at) == Some(POP_RBP) => Some(jump),
               _ => None,
            }
         },
         _ => head.first(),
      };
      match jump.map(|step| step.op) {
         Some(Op::Jump(tail)) if !func.holds(tail) => tail,
         _ => target,
      }
   }

   #[must_use]
   pub fn behind_frame<'s>(&self, head: &'s [Step]) -> &'s [Step] {
      const FRAME: Op = Op::Move { dst: 5, src: 4 };
      const PUSH_RBP: [u8; 1] = [0x55];
      match head {
         [push, frame, rest @ ..]
            if self.isa != Isa::Aarch64
               && frame.op == FRAME
               && self.bytes(push.at) == Some(PUSH_RBP) =>
         {
            rest
         },
         _ => head,
      }
   }

   pub fn reached(
      &self,
      from: impl IntoIterator<Item = usize>,
      largest: usize,
      depth: usize,
   ) -> impl Iterator<Item = Func<'_>> {
      let mut waiting = from.into_iter().map(|at| (at, 1)).collect::<VecDeque<_>>();
      let mut seen = HashSet::new();
      std::iter::from_fn(move || {
         while let Some((at, level)) = waiting.pop_front() {
            let func = self.function(at).filter(|func| func.size() <= largest);
            if let Some(func) = func
               && seen.insert(at)
            {
               if level < depth {
                  waiting.extend(func.calls().into_iter().map(|callee| (callee, level + 1)));
               }
               return Some(func);
            }
         }
         None
      })
   }

   pub fn uses(&self, address: usize) -> impl Iterator<Item = usize> + '_ {
      self.each_load(address..address + 1).map(|(site, _)| site)
   }

   pub fn text_uses(&self, text: &[u8]) -> impl Iterator<Item = usize> + '_ {
      self.text(text).into_iter().flat_map(|at| self.uses(at))
   }

   pub fn text_users(&self, text: &[u8]) -> FuncList<'_> {
      self.funcs(self.text_uses(text))
   }

   #[must_use]
   pub fn x86(&self, step: &Step) -> Option<iced_x86::Instruction> {
      let code = self.image.read(step.at, usize::from(step.len))?;
      let mut decoder =
         iced_x86::Decoder::with_ip(64, code, step.at as u64, iced_x86::DecoderOptions::NONE);
      Some(decoder.decode())
   }

   #[must_use]
   pub fn touches(&self, step: &Step) -> Vec<Touch> {
      use iced_x86::{
         InstructionInfoFactory,
         OpAccess,
         Register,
      };
      if !matches!(step.native, Native::X86(_)) {
         let touch = |place, writes| Touch { place, writes };
         let loads = step.op.loads().map(|(_, place)| touch(place, false));
         let stores = step.op.stores().map(|(_, place)| touch(place, true));
         let vectors = step.op.lanes().map(|lane| touch(lane.place, lane.writes));
         return loads.chain(stores).chain(vectors).collect();
      }
      let Some(insn) = self.x86(step) else {
         return Vec::new();
      };
      let mut factory = InstructionInfoFactory::new();
      let used = factory.info(&insn).used_memory().iter();
      let plain = used.filter(|used| used.index() == Register::None && used.base().is_gpr64());
      let touched = plain.filter_map(|used| {
         let disp = used.displacement().cast_signed();
         let place = Place {
            base: Reg::try_from(used.base().number()).ok()?,
            disp: isize::try_from(disp).ok()?,
            size: u8::try_from(used.memory_size().size()).ok()?,
         };
         let writes = matches!(
            used.access(),
            OpAccess::Write | OpAccess::ReadWrite | OpAccess::CondWrite
         );
         Some(Touch { place, writes })
      });
      touched.collect()
   }

   #[must_use]
   pub fn lanes(&self, step: &Step) -> Vec<Lane> {
      use iced_x86::{
         Mnemonic,
         OpKind,
         Register,
      };
      if !matches!(
         step.native,
         Native::X86(Mnemonic::Movups | Mnemonic::Movaps | Mnemonic::Movdqu | Mnemonic::Movdqa)
      ) {
         return step.op.lanes().collect();
      }
      let moved = self.x86(step).and_then(|insn| {
         let writes = match (insn.op0_kind(), insn.op1_kind()) {
            (OpKind::Register, OpKind::Memory) => false,
            (OpKind::Memory, OpKind::Register) => true,
            _ => return None,
         };
         let base = insn.memory_base();
         let vector = insn.op_register(u32::from(writes));
         if insn.memory_index() != Register::None || !base.is_gpr64() || !vector.is_xmm() {
            return None;
         }
         Some(Lane {
            reg: Reg::try_from(vector.number()).ok()?,
            place: Place {
               base: Reg::try_from(base.number()).ok()?,
               disp: isize::try_from(insn.memory_displacement64().cast_signed()).ok()?,
               size: 16,
            },
            writes,
         })
      });
      moved.into_iter().collect()
   }

   #[must_use]
   pub fn sets_vector(&self, step: &Step) -> Option<Reg> {
      if !matches!(step.native, Native::X86(_)) {
         return None;
      }
      let first = self.x86(step)?.op0_register();
      if first.is_xmm() {
         Reg::try_from(first.number()).ok()
      } else {
         None
      }
   }

   #[must_use]
   pub fn repeats_movsb(&self, step: &Step) -> bool {
      matches!(step.native, Native::X86(iced_x86::Mnemonic::Movsb))
         && self.x86(step).is_some_and(|insn| insn.has_rep_prefix())
   }

   #[must_use]
   pub fn changed(&self, step: &Step) -> Option<Place> {
      use iced_x86::{
         OpKind,
         Register,
      };
      let insn = self.x86(step)?;
      let base = insn.memory_base().full_register();
      if insn.op0_kind() != OpKind::Memory
         || insn.memory_index() != Register::None
         || !base.is_gpr64()
      {
         return None;
      }
      Some(Place {
         base: Reg::try_from(base.number()).ok()?,
         disp: isize::try_from(insn.memory_displacement64().cast_signed()).ok()?,
         size: u8::try_from(insn.memory_size().size()).ok()?,
      })
   }

   #[must_use]
   pub fn cleared(&self, step: &Step) -> Option<Place> {
      if !matches!(step.native, Native::X86(iced_x86::Mnemonic::And)) {
         return None;
      }
      let place = self.changed(step)?;
      let insn = self.x86(step)?;
      (insn.op1_kind() != iced_x86::OpKind::Register && insn.immediate(1) == 0).then_some(place)
   }

   #[must_use]
   pub fn stored(&self, step: &Step) -> Option<(Value, Place)> {
      let cleared = || Some((Value::Imm(0), self.cleared(step)?));
      step.op.store().or_else(cleared)
   }

   fn incremented(&self, step: &Step) -> Option<Reg> {
      if !matches!(step.native, Native::X86(iced_x86::Mnemonic::Inc)) {
         return None;
      }
      let reg = self.x86(step)?.op0_register();
      if reg.is_gpr64() {
         Reg::try_from(reg.number()).ok()
      } else {
         None
      }
   }
}
