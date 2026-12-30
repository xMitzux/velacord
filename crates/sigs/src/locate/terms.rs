use std::{
   collections::{
      HashMap,
      hash_map::Entry,
   },
   rc::Rc,
};

use iced_x86::{
   Instruction,
   Mnemonic,
   OpKind,
   Register,
};
use phoenix_hook::arm64::Insn;

use crate::index::{
   CodeMap,
   Func,
   Isa,
   Native,
   Op,
   Place,
   Reg,
   Step,
   Value,
   flow::{
      self,
      Val,
   },
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Term {
   Unknown,
   Arg(Reg),
   Returned(usize),
   Stack(isize),
   Number(u64),
   Field(Rc<Self>, isize, u8),
   Moved(Rc<Self>, isize),
   Sum(Rc<Self>, Rc<Self>),
   Times(Rc<Self>, usize),
}

impl Term {
   pub(super) fn field(&self, disp: isize, size: u8) -> Self {
      match self {
         Self::Unknown => Self::Unknown,
         Self::Moved(base, by) => base.field(by.wrapping_add(disp), size),
         _ => Self::Field(Rc::new(self.clone()), disp, size),
      }
   }

   pub(super) fn word(&self, disp: isize) -> Self {
      self.field(disp, 8)
   }

   pub(super) fn moved(&self, by: isize) -> Self {
      let (base, by) = match self {
         Self::Unknown => return Self::Unknown,
         Self::Stack(at) => return Self::Stack(at.wrapping_add(by)),
         Self::Number(number) => return Self::Number(number.wrapping_add_signed(by as i64)),
         _ if by == 0 => return self.clone(),
         Self::Moved(base, already) => (Rc::clone(base), already.wrapping_add(by)),
         _ => (Rc::new(self.clone()), by),
      };
      if by == 0 {
         Rc::unwrap_or_clone(base)
      } else {
         Self::Moved(base, by)
      }
   }

   pub(super) fn times(&self, factor: usize) -> Self {
      if factor == 1 {
         return self.clone();
      }
      let (base, factor) = match self {
         Self::Unknown => return Self::Unknown,
         Self::Number(number) => return Self::Number(number.wrapping_mul(factor as u64)),
         Self::Times(base, already) => (Rc::clone(base), already.saturating_mul(factor)),
         _ => (Rc::new(self.clone()), factor),
      };
      Self::Times(base, factor)
   }

   pub(super) fn plus(&self, other: &Self) -> Self {
      let folded = |term: &Self, add: &Self| {
         match add {
            Self::Unknown => Some(Self::Unknown),
            Self::Number(by) => {
               let by = isize::try_from(by.cast_signed());
               Some(by.map_or(Self::Unknown, |by| term.moved(by)))
            },
            Self::Times(same, count) if **same == *term => Some(term.times(count + 1)),
            _ => (add == term).then(|| term.times(2)),
         }
      };
      let folded = folded(self, other).or_else(|| folded(other, self));
      folded.unwrap_or_else(|| Self::Sum(Rc::new(self.clone()), Rc::new(other.clone())))
   }

   pub(super) fn field_of(&self, owner: &Self, size: u8) -> Option<isize> {
      match self {
         Self::Field(base, disp, wide) if **base == *owner && *wide == size => Some(*disp),
         _ => None,
      }
   }

   pub(super) fn given(isa: Isa, position: usize) -> Self {
      isa.arg(position).map_or(Self::Unknown, Self::Arg)
   }

   pub(super) fn past(&self, owner: &Self) -> Option<isize> {
      match self {
         Self::Moved(base, by) if **base == *owner => Some(*by),
         _ if self == owner => Some(0),
         _ => None,
      }
   }

   pub(super) fn element_of(&self, list: &Self, index: &Self) -> Option<(isize, usize)> {
      let Self::Sum(one, other) = self else {
         return None;
      };
      [(one, other), (other, one)]
         .into_iter()
         .find_map(|(start, element)| {
            let Self::Times(at, stride) = &**element else {
               return None;
            };
            let field = start.field_of(list, 8)?;
            (**at == *index).then_some((field, *stride))
         })
   }

   pub(super) const fn number(&self) -> Option<u64> {
      if let Self::Number(number) = self {
         Some(*number)
      } else {
         None
      }
   }
}

pub(super) struct Guard {
   pub value:  Term,
   pub equals: u64,
   pub target: Option<usize>,
}

#[derive(PartialEq, Eq)]
pub(super) struct Change {
   pub owner: Term,
   pub disp:  isize,
   pub size:  u8,
   pub by:    isize,
}

impl Change {
   pub(super) const fn word(owner: Term, disp: isize, by: isize) -> Self {
      Self {
         owner,
         disp,
         size: 8,
         by,
      }
   }
}

#[derive(Clone)]
struct State {
   regs:     [Term; 32],
   stack:    HashMap<isize, Term>,
   compared: Option<(Term, Term)>,
}

pub(super) struct Moment<'a> {
   ix:       &'a CodeMap<'a>,
   pub at:   usize,
   pub step: &'a Step,
   state:    &'a State,
}

pub(super) fn evaluate<'a>(
   ix: &'a CodeMap<'a>,
   steps: &'a [Step],
   mut visit: impl FnMut(&Moment<'_>),
) {
   let mut live = Some(State::entry());
   let mut arriving = HashMap::<usize, State>::new();
   flow::walk(ix.isa, steps, |at, step, known| {
      if let Some(joined) = arriving.remove(&step.at) {
         match &mut live {
            Some(state) => state.agree_with(&joined),
            None => live = Some(joined),
         }
      }
      let Some(state) = &mut live else {
         return;
      };
      for (term, value) in state.regs.iter_mut().zip(known) {
         if let Val::Stack(at) = value {
            *term = Term::Stack(*at);
         }
      }
      let moment = Moment {
         ix,
         at,
         step,
         state,
      };
      visit(&moment);
      let compared = moment.compared();
      let ends_flags = moment.sets_flags();
      let writes = moment.writes();
      if compared.is_some() || ends_flags {
         state.compared = compared;
      }
      let calls = flow::calls(step) && !flow::checks_stack(ix.isa, steps, at);
      state.advance(ix.isa, step, calls, writes);
      if calls {
         state.regs[usize::from(ix.isa.ret())] = Term::Returned(at);
      }
      if let Op::Fork(target) | Op::Jump(target) = step.op
         && target > step.at
      {
         match arriving.entry(target) {
            Entry::Occupied(joined) => joined.into_mut().agree_with(state),
            Entry::Vacant(first) => {
               first.insert(state.clone());
            },
         }
      }
      let leaves = matches!(step.op, Op::Ret | Op::Jump(_));
      let leaves_unnamed = matches!(
         step.native,
         Native::Arm64(Insn::Br { .. }) | Native::X86(Mnemonic::Jmp)
      );
      if leaves || leaves_unnamed {
         live = None;
      }
   });
}

pub(super) fn evaluate_flat<'a>(
   ix: &'a CodeMap<'a>,
   func: &Func<'_>,
   visit: impl FnMut(&Moment<'_>),
) {
   evaluate(ix, &func.plain_steps(), visit);
}

impl State {
   fn entry() -> Self {
      Self {
         regs:     std::array::from_fn(|reg| Term::Arg(reg.to_le_bytes()[0])),
         stack:    HashMap::new(),
         compared: None,
      }
   }

   fn agree_with(&mut self, other: &Self) {
      let regs = self.regs.iter_mut().zip(&other.regs);
      for (lost, _) in regs.filter(|(mine, theirs)| *mine != *theirs) {
         *lost = Term::Unknown;
      }
      let stack = &other.stack;
      self
         .stack
         .retain(|slot, held| stack.get(slot) == Some(held));
      if self.compared != other.compared {
         self.compared = None;
      }
   }

   fn advance(&mut self, isa: Isa, step: &Step, calls: bool, writes: Vec<(Reg, Term)>) {
      const WORD: isize = 8;
      let stored = step
         .op
         .stores()
         .filter_map(|(value, place)| {
            let Term::Stack(base) = self.regs[usize::from(place.base)] else {
               return None;
            };
            Some((
               base.wrapping_add(place.disp),
               place.size,
               self.value(isa, value),
            ))
         })
         .collect::<Vec<_>>();
      for &(at, size, _) in &stored {
         let end = at.saturating_add(isize::from(size));
         self
            .stack
            .retain(|&slot, _| slot.saturating_add(WORD) <= at || slot >= end);
      }
      self
         .stack
         .extend(stored.into_iter().map(|(at, _, held)| (at, held)));
      let lost = step.writes | if calls { isa.caller_saved() } else { 0 };
      for (reg, term) in self.regs.iter_mut().enumerate() {
         if lost & 1 << reg != 0 {
            *term = Term::Unknown;
         }
      }
      for (reg, term) in writes {
         self.regs[usize::from(reg)] = term;
      }
   }

   fn value(&self, isa: Isa, value: Value) -> Term {
      match value {
         Value::Imm(number) => Term::Number(number),
         Value::Reg(_) if isa.is_zero(value) => Term::Number(0),
         Value::Reg(reg) => self.regs[usize::from(reg)].clone(),
      }
   }
}

impl Moment<'_> {
   pub(super) fn reg(&self, reg: Reg) -> Term {
      self.state.regs[usize::from(reg)].clone()
   }

   pub(super) fn arg(&self, position: usize) -> Term {
      let isa = self.ix.isa;
      let spilled = isa.spill_slot(position);
      let spilled = spilled.map(|slot| self.read(&self.reg(isa.sp()), slot, 8));
      let passed = || isa.arg(position).map_or(Term::Unknown, |reg| self.reg(reg));
      spilled.unwrap_or_else(passed)
   }

   pub(super) fn value(&self, value: Value) -> Term {
      self.state.value(self.ix.isa, value)
   }

   pub(super) fn held_at(&self, wanted: &Term) -> impl Iterator<Item = isize> {
      self
         .state
         .stack
         .iter()
         .filter(move |(_, held)| *held == wanted)
         .map(|(&slot, _)| slot)
   }

   pub(super) fn read(&self, from: &Term, disp: isize, size: u8) -> Term {
      let Term::Stack(base) = from else {
         return from.field(disp, size);
      };
      let at = base.wrapping_add(disp);
      match self.state.stack.get(&at) {
         Some(held) => held.clone(),
         None if at >= 0 => Term::Stack(at).field(0, size),
         None => Term::Unknown,
      }
   }

   pub(super) fn is_call_to(&self, callee: usize) -> bool {
      self.step.op == Op::Call(callee)
   }

   pub(super) fn guard(&self) -> Option<Guard> {
      let branch = if let Op::Fork(target) = self.step.op {
         Some(target)
      } else {
         None
      };
      let (value, equals) = match self.step.native {
         Native::Arm64(Insn::Cbz {
            rt, nonzero: false, ..
         }) => (self.reg(rt), 0),
         Native::Arm64(Insn::Cbz { rt, .. }) if matches!(self.reg(rt), Term::Field(.., 1)) => {
            (self.reg(rt), 1)
         },
         Native::X86(Mnemonic::Je) | Native::Arm64(Insn::BCond { cond: 0, .. }) => {
            branch?;
            let (value, wanted) = self.state.compared.clone()?;
            (value, wanted.number()?)
         },
         _ => {
            let (value, wanted) = self.compared()?;
            let equals = wanted.number()?;
            return Some(Guard {
               value,
               equals,
               target: None,
            });
         },
      };
      Some(Guard {
         value,
         equals,
         target: branch,
      })
   }

   pub(super) fn change(&self) -> Option<Change> {
      if let Some((value, place)) = self.step.op.store() {
         let Place { disp, size, .. } = place;
         let owner = self.reg(place.base);
         let Term::Moved(field, by) = self.value(value) else {
            return None;
         };
         return (*field == owner.field(disp, size)).then_some(Change {
            owner,
            disp,
            size,
            by,
         });
      }
      let by = match self.step.native {
         Native::X86(Mnemonic::Inc) => 1,
         Native::X86(Mnemonic::Dec) => -1,
         _ => return None,
      };
      let Place { base, disp, size } = self.ix.changed(self.step)?;
      Some(Change {
         owner: self.reg(base),
         disp,
         size,
         by,
      })
   }

   pub(super) fn compared(&self) -> Option<(Term, Term)> {
      if let Op::Cmp { reg, value } = self.step.op {
         return Some((self.reg(reg), Term::Number(value)));
      }
      if let Some((place, value)) = self.step.op.compares() {
         let field = self.reg(place.base).field(place.disp, place.size);
         return Some((field, Term::Number(value)));
      }
      match self.step.native {
         Native::Arm64(Insn::CmpReg { rn, rm, .. }) => Some((self.reg(rn), self.reg(rm))),
         Native::Arm64(Insn::Other(word)) => {
            const CMP_UXTW: u32 = 0xEB20_401F;
            const OPERANDS: u32 = 0x001F_03E0;
            (word & !OPERANDS == CMP_UXTW).then(|| (self.arm_reg(word, 5), self.arm_reg(word, 16)))
         },
         Native::X86(Mnemonic::Cmp | Mnemonic::Test) => {
            let insn = self.ix.x86(self.step)?;
            let (left, right) = (self.operand(&insn, 0), self.operand(&insn, 1));
            if insn.mnemonic() == Mnemonic::Cmp {
               return Some((left, right));
            }
            (left == right).then_some((left, Term::Number(0)))
         },
         _ => None,
      }
   }

   fn sets_flags(&self) -> bool {
      if matches!(self.step.op, Op::Fork(_) | Op::Jump(_) | Op::Ret) || flow::calls(self.step) {
         return true;
      }
      match self.step.native {
         Native::X86(_) => {
            self
               .ix
               .x86(self.step)
               .is_some_and(|insn| insn.rflags_modified() != 0)
         },
         Native::Arm64(Insn::Other(word)) => word & 0x3F00_0000 == 0x3100_0000,
         _ => false,
      }
   }

   fn writes(&self) -> Vec<(Reg, Term)> {
      match self.step.op {
         Op::Addr { reg, target } => vec![(reg, Term::Number(target as u64))],
         Op::Imm { reg, value } => vec![(reg, Term::Number(value))],
         Op::Move { dst, src } => vec![(dst, self.reg(src))],
         Op::Offset { reg, base, disp } => vec![(reg, self.reg(base).moved(disp))],
         Op::LoadAt {
            reg,
            base,
            index,
            scale,
            disp,
            size,
         } => {
            let element = self
               .reg(base)
               .plus(&self.reg(index).times(usize::from(scale)));
            vec![(reg, self.read(&element, disp, size))]
         },
         Op::Load { .. } | Op::LoadPair { .. } => {
            let loads = self.step.op.loads();
            loads
               .map(|(reg, place)| {
                  (
                     reg,
                     self.read(&self.reg(place.base), place.disp, place.size),
                  )
               })
               .collect()
         },
         Op::Store { .. } | Op::StorePair { .. } => Vec::new(),
         _ => self.computed().into_iter().collect(),
      }
   }

   fn computed(&self) -> Option<(Reg, Term)> {
      match self.step.native {
         Native::Arm64(Insn::Other(word)) => self.arm_computed(word),
         Native::X86(_) => self.x86_computed(),
         _ => None,
      }
   }

   fn arm_reg(&self, word: u32, field: u32) -> Term {
      self.reg((word >> field & 0x1F) as Reg)
   }

   fn arm_computed(&self, word: u32) -> Option<(Reg, Term)> {
      const NEGATIVE: u32 = 1 << 30;
      let dst = (word & 0x1F) as Reg;
      let (left, right) = (self.arm_reg(word, 5), self.arm_reg(word, 16));
      let is_add_imm = word & 0x9F40_0000 == 0x9100_0000 && dst != 31;
      let is_add_lsl = word & 0xFFE0_0000 == 0x8B00_0000;
      let is_umaddl = word & 0xFFE0_8000 == 0x9BA0_0000;
      let result = if is_add_imm {
         let by = isize::try_from(word >> 10 & 0xFFF).ok()?;
         left.moved(if word & NEGATIVE == 0 { by } else { -by })
      } else if is_add_lsl {
         left.plus(&right.times(1_usize.checked_shl(word >> 10 & 0x3F)?))
      } else if is_umaddl {
         let stride = usize::try_from(right.number()?).ok()?;
         self.arm_reg(word, 10).plus(&left.times(stride))
      } else {
         return None;
      };
      Some((dst, result))
   }

   fn x86_computed(&self) -> Option<(Reg, Term)> {
      let insn = self.ix.x86(self.step)?;
      let dst = gpr(insn.op0_register())?;
      let before = self.reg(dst);
      let result = match insn.mnemonic() {
         Mnemonic::Lea => self.memory(&insn),
         Mnemonic::Inc => before.moved(1),
         Mnemonic::Dec => before.moved(-1),
         Mnemonic::Shl => before.times(1_usize.checked_shl(u32::from(insn.immediate8()))?),
         Mnemonic::Imul => {
            let factor = usize::try_from(insn.try_immediate(2).ok()?).ok()?;
            self.operand(&insn, 1).times(factor)
         },
         Mnemonic::Add => before.plus(&self.operand(&insn, 1)),
         Mnemonic::Sub => {
            let by = insn.try_immediate(1).ok()?.cast_signed().checked_neg()?;
            before.moved(isize::try_from(by).ok()?)
         },
         _ => return None,
      };
      Some((dst, result))
   }

   fn operand(&self, insn: &Instruction, index: u32) -> Term {
      match insn.op_kind(index) {
         OpKind::Register => {
            gpr(insn.op_register(index)).map_or(Term::Unknown, |reg| self.reg(reg))
         },
         OpKind::Memory => {
            let size = u8::try_from(insn.memory_size().size()).unwrap_or(0);
            self.memory(insn).field(0, size)
         },
         _ => {
            insn
               .try_immediate(index)
               .map_or(Term::Unknown, Term::Number)
         },
      }
   }

   fn memory(&self, insn: &Instruction) -> Term {
      let Some(base) = gpr(insn.memory_base()).map(|base| self.reg(base)) else {
         return Term::Unknown;
      };
      let element = match gpr(insn.memory_index()) {
         Some(index) => base.plus(&self.reg(index).times(insn.memory_index_scale() as usize)),
         None => base,
      };
      isize::try_from(insn.memory_displacement64().cast_signed())
         .map_or(Term::Unknown, |by| element.moved(by))
   }
}

pub(super) fn gpr(register: Register) -> Option<Reg> {
   let full = register.full_register();
   if full.is_gpr64() {
      Reg::try_from(full.number()).ok()
   } else {
      None
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn sums_fold_from_either_side() {
      let arg = Term::Arg(6);
      let sums = [
         (Term::Number(40), Term::Number(2), Term::Number(42)),
         (Term::Unknown, arg.clone(), Term::Unknown),
         (Term::Unknown, Term::Number(9), Term::Unknown),
         (Term::Number(9), arg.clone(), arg.moved(9)),
         (arg.times(4), arg.clone(), arg.times(5)),
         (arg.times(3), arg.times(3), arg.times(6)),
         (
            arg.moved(5),
            Term::Number(5_u64.wrapping_neg()),
            arg.clone(),
         ),
      ];
      for (left, right, sum) in sums {
         assert_eq!(left.plus(&right), sum);
         assert_eq!(right.plus(&left), sum);
      }
      assert_eq!(arg.times(1), arg);
      assert_eq!(Term::Number(6).times(7), Term::Number(42));
   }

   #[test]
   fn terms_fold_what_they_can() {
      let arg = Term::Arg(1);
      assert_eq!(arg.moved(8).moved(-8), arg);
      assert_eq!(arg.moved(8).field(4, 4), arg.field(12, 4));
      assert_eq!(arg.plus(&arg.times(4)), arg.times(5));
      assert_eq!(arg.plus(&arg), arg.times(2));
      assert_eq!(arg.plus(&Term::Number(3)), arg.moved(3));
      assert_eq!(Term::Stack(8).moved(8), Term::Stack(16));
      assert_eq!(Term::Unknown.plus(&arg), Term::Unknown);
      assert_eq!(arg.word(0x10).field_of(&arg, 8), Some(0x10));
      assert_eq!(arg.word(0x10).field_of(&arg, 4), None);
      assert_eq!(arg.moved(0x10).past(&arg), Some(0x10));
      assert_eq!(arg.past(&arg), Some(0));
      assert_eq!(arg.word(0).past(&arg), None);
   }
}
