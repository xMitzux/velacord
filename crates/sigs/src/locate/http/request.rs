use std::collections::{
   BTreeMap,
   BTreeSet,
   HashMap,
   HashSet,
};

use iced_x86::{
   ConditionCode,
   Mnemonic,
};
use phoenix_hook::arm64::Insn;

use super::{
   BODY_BYTES,
   BodyLayout,
   HEADERS_SIZE,
   STRING_BYTES,
   ShapeOfRequest,
};
use crate::{
   Found,
   index::{
      CodeMap,
      Lane,
      Native,
      Op,
      Place,
      Reg,
      Step,
      Value,
      flow,
   },
   locate::terms::gpr,
   pick::Pick,
};

const VECTOR: u8 = 16;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Held {
   Request(usize),
   Word(usize),
   Less(usize, u64),
   Stack(isize),
   Number(u64),
}

impl Held {
   const fn moved(self, by: isize) -> Option<Self> {
      const WIDEST: usize = 0x1000;
      let close = by.unsigned_abs() < WIDEST;
      match self {
         _ if by == 0 => Some(self),
         Self::Stack(at) => Some(Self::Stack(at + by)),
         Self::Request(at) if by > 0 && close => Some(Self::Request(at + by.unsigned_abs())),
         Self::Word(at) if by < 0 && close => Some(Self::Less(at, by.unsigned_abs() as u64)),
         _ => None,
      }
   }

   const fn tag(self) -> Option<(usize, u64)> {
      match self {
         Self::Word(at) => Some((at, 0)),
         Self::Less(at, by) => Some((at, by)),
         _ => None,
      }
   }
}

struct Reader<'ix> {
   ix:         &'ix CodeMap<'ix>,
   regs:       [Option<Held>; 32],
   vectors:    [Option<usize>; 32],
   stack:      HashMap<isize, Held>,
   end:        usize,
   method_url: [Reg; 2],
   called:     [Option<usize>; 2],
   named:      Option<[Option<usize>; 2]>,
   blocks:     HashSet<usize>,
   dispatched: BTreeSet<(usize, u64)>,
   compared:   BTreeMap<(usize, u64), HashSet<u64>>,
}

pub(super) fn shape_of_request(ix: &CodeMap<'_>, steps: &[Step]) -> Found<ShapeOfRequest> {
   let mut reader = Reader::new(ix)?;
   for at in 0..steps.len() {
      reader.read(steps, at);
   }
   reader.layout()
}

impl<'ix> Reader<'ix> {
   fn new(ix: &'ix CodeMap<'ix>) -> Found<Self> {
      let isa = ix.isa;
      let mut regs = [None; 32];
      regs[usize::from(isa.takes(1)?)] = Some(Held::Request(0));
      regs[usize::from(isa.sp())] = Some(Held::Stack(0));
      Ok(Self {
         ix,
         regs,
         vectors: [None; 32],
         stack: HashMap::new(),
         end: 0,
         method_url: [isa.takes_after_slot(1)?, isa.takes_after_slot(2)?],
         called: [None; 2],
         named: None,
         blocks: HashSet::new(),
         dispatched: BTreeSet::new(),
         compared: BTreeMap::new(),
      })
   }

   fn reg(&self, reg: Reg) -> Option<Held> {
      self.regs[usize::from(reg)]
   }

   fn at(&self, place: Place) -> Option<Held> {
      self.reg(place.base)?.moved(place.disp)
   }

   fn field_behind(&self, reg: Reg) -> Option<usize> {
      match self.reg(reg)? {
         Held::Request(at) => Some(at),
         Held::Stack(slot) => {
            match self.stack.get(&slot)? {
               Held::Word(at) => Some(*at),
               _ => None,
            }
         },
         _ => None,
      }
   }

   fn read(&mut self, steps: &[Step], at: usize) {
      let step = &steps[at];
      if self.duplicates_headers(step) {
         self.named.get_or_insert(self.called);
      }
      if flow::calls(step) {
         self.called = self.method_url.map(|reg| self.field_behind(reg));
         self.blocks.clear();
         if !flow::checks_stack(self.ix.isa, steps, at) {
            self.vectors = [None; 32];
            for reg in 0..32 {
               if self.ix.isa.caller_saved() & 1 << reg != 0 {
                  self.regs[reg] = None;
               }
            }
         }
         return;
      }
      self.note_tag(step);
      self.move_vectors(step);
      self.advance(step);
   }

   fn duplicates_headers(&self, step: &Step) -> bool {
      const RSI: Reg = 6;
      const RCX: Reg = 1;
      let isa = self.ix.isa;
      let unit = match step.native {
         Native::X86(Mnemonic::Movsb) => 1,
         Native::X86(Mnemonic::Movsd) => 4,
         Native::X86(Mnemonic::Movsq) => 8,
         _ => 0,
      };
      let repeats = || self.ix.x86(step).is_some_and(|insn| insn.has_rep_prefix());
      let (from, count, unit) = match (isa.arg(1), isa.arg(2)) {
         _ if unit != 0 && repeats() => (RSI, RCX, unit),
         (Some(from), Some(len)) if flow::calls(step) => (from, len, 1),
         _ => return false,
      };
      let units = (HEADERS_SIZE / unit) as u64;
      self.reg(from) == Some(Held::Request(0)) && self.reg(count) == Some(Held::Number(units))
   }

   fn note_tag(&mut self, step: &Step) {
      match (step.op, step.native) {
         (Op::LoadAt { base, index, .. }, native) => {
            let regs = match native {
               Native::X86(Mnemonic::Movsxd) => [index; 2],
               Native::X86(_) => return,
               _ => [base, index],
            };
            let mut tags = regs.into_iter().filter_map(|reg| self.reg(reg)?.tag());
            self.dispatched.extend(tags.next());
         },
         (Op::Cmp { reg, value }, _) => {
            if let Some(Held::Less(at, by)) = self.reg(reg) {
               self.compared.entry((at, by)).or_default().insert(value);
            }
         },
         _ => {},
      }
   }

   fn move_vectors(&mut self, step: &Step) {
      if let Some(reg) = self.ix.sets_vector(step) {
         self.vectors[usize::from(reg)] = None;
      }
      for Lane { reg, place, writes } in self.ix.lanes(step) {
         let at = self.at(place);
         self.reach(at, place.size);
         let vector = &mut self.vectors[usize::from(reg)];
         match at {
            Some(Held::Stack(slot)) if writes => {
               match vector.filter(|_| place.size == VECTOR) {
                  Some(at) => self.stack.insert(slot, Held::Word(at)),
                  None => self.stack.remove(&slot),
               };
            },
            Some(Held::Request(at)) if !writes && place.size == VECTOR => {
               *vector = Some(at);
               if at < HEADERS_SIZE && at.is_multiple_of(usize::from(VECTOR)) {
                  self.blocks.insert(at);
               }
            },
            _ if !writes => *vector = None,
            _ => {},
         }
      }
      if self.blocks.len() == HEADERS_SIZE / usize::from(VECTOR)
         && self.called.iter().all(Option::is_some)
      {
         self.named.get_or_insert(self.called);
      }
   }

   fn reach(&mut self, at: Option<Held>, size: u8) {
      if let Some(Held::Request(at)) = at {
         self.end = self.end.max(at + usize::from(size));
      }
   }

   fn advance(&mut self, step: &Step) {
      const LOST_FRAME: Held = Held::Stack(isize::MIN / 2);
      let isa = self.ix.isa;
      let less = self.subtracted(step);
      let mut next = self.regs;
      for (reg, held) in next.iter_mut().enumerate() {
         if step.writes & 1 << reg != 0 {
            *held = None;
         }
      }
      let mut set = |reg: Reg, held: Option<Held>| next[usize::from(reg)] = held;
      match step.op {
         Op::Imm { reg, value } => set(reg, Some(Held::Number(value))),
         Op::Move { dst, src } => set(dst, self.reg(src)),
         Op::Offset { reg, base, disp } => set(reg, self.at(Place::word(base, disp))),
         _ => {},
      }
      for (reg, place) in step.op.loads() {
         let from = self.at(place);
         self.reach(from, place.size);
         if !isa.is_zero(Value::Reg(reg)) {
            set(reg, match from {
               Some(Held::Request(at)) => Some(Held::Word(at)),
               Some(Held::Stack(slot)) => self.stack.get(&slot).copied(),
               _ => None,
            });
         }
      }
      for (value, place) in step.op.stores() {
         let into = self.at(place);
         self.reach(into, place.size);
         let Some(Held::Stack(slot)) = into else {
            continue;
         };
         let kept = match value {
            Value::Reg(reg) if place.size == 8 => self.reg(reg),
            _ => None,
         };
         match kept {
            Some(held @ (Held::Request(_) | Held::Word(_))) => self.stack.insert(slot, held),
            _ => self.stack.remove(&slot),
         };
      }
      if let Some((reg, by)) = step.moved_base {
         set(reg, self.at(Place::word(reg, by)));
      }
      if let Some((reg, held)) = less {
         set(reg, Some(held));
      }
      next[usize::from(isa.sp())].get_or_insert(LOST_FRAME);
      self.regs = next;
   }

   fn subtracted(&self, step: &Step) -> Option<(Reg, Held)> {
      let either = |dst: Reg, first: Reg, second: Reg| {
         match [self.reg(first)?, self.reg(second)?] {
            [less @ Held::Less(..), Held::Number(_)] | [Held::Number(_), less @ Held::Less(..)] => {
               Some((dst, less))
            },
            _ => None,
         }
      };
      match step.native {
         Native::X86(mnemonic) => {
            let insn = self.ix.x86(step)?;
            let dst = gpr(insn.op0_register()).filter(|_| insn.op0_register().is_gpr64())?;
            if insn.condition_code() != ConditionCode::None {
               return either(dst, dst, gpr(insn.op1_register())?);
            }
            match (mnemonic, self.reg(dst)?) {
               (Mnemonic::Sub, Held::Word(at)) => {
                  let by = insn.try_immediate(1).ok()?.cast_signed();
                  Some((dst, Held::Less(at, u64::try_from(by).ok()?)))
               },
               _ => None,
            }
         },
         Native::Arm64(Insn::Other(word)) if word & 0x7FE0_0C00 == 0x1A80_0000 => {
            let reg = |from: u32| Reg::try_from(word >> from & 31).ok();
            either(reg(0)?, reg(5)?, reg(16)?)
         },
         _ => None,
      }
   }

   fn layout(self) -> Found<ShapeOfRequest> {
      const DISPATCH: usize = 2;
      let Some([Some(method), Some(url)]) = self.named else {
         return Err(format!(
            "no call before the headers move takes a method and a URL: {:x?}",
            self.named
         ));
      };
      let mut tags = self.dispatched;
      if tags.is_empty() {
         let compared = self.compared.into_iter();
         tags.extend(compared.filter_map(|(tag, seen)| (seen.len() >= DISPATCH).then_some(tag)));
      }
      let (body, empty) = tags.into_iter().single("the tag of the request's body")?;
      let size = self.end.next_multiple_of(8);
      let mut fields = [
         (0, HEADERS_SIZE),
         (body, BODY_BYTES),
         (url, STRING_BYTES),
         (method, STRING_BYTES),
         (size, 0),
      ];
      fields[..4].sort_unstable();
      let apart = fields.is_sorted_by(|(at, len), (next, _)| at + len <= *next);
      if !apart || fields.iter().any(|(at, _)| !at.is_multiple_of(8)) {
         return Err(format!(
            "the request's fields do not fit its {size:#x} bytes: {fields:x?}"
         ));
      }
      Ok(ShapeOfRequest {
         bytes: size,
         body: BodyLayout { at: body, empty },
         url,
         method,
      })
   }
}
