use std::{
   collections::HashMap,
   hash::Hash,
};

use iced_x86::{
   self as iced,
   Decoder,
   FlowControl,
   Instruction,
   Mnemonic,
   OpAccess,
   OpKind,
   Register,
};
use phoenix_hook::x86;

use crate::{
   Found,
   index::{
      CodeMap,
      Func,
      Isa,
   },
};

const WORD: i64 = 8;
const ARGS_ON_STACK: usize = 20;
const FLOATS: u32 = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Abi(x86::Abi);

impl Abi {
   pub fn of(isa: Isa) -> Found<Self> {
      match isa {
         Isa::X86_64 { win64 } => {
            Ok(Self(if win64 {
               x86::Abi::Win64
            } else {
               x86::Abi::SysV
            }))
         },
         _ => Err("this isn't code for x86-64".to_owned()),
      }
   }

   const fn is_win64(self) -> bool {
      matches!(self.0, x86::Abi::Win64)
   }

   pub const fn regs(self) -> &'static [Register] {
      self.0.arg_regs()
   }

   pub fn reg(self, n: usize) -> Register {
      self.regs().get(n).copied().unwrap_or(Register::None)
   }

   pub fn stack(self, n: usize) -> Option<i64> {
      const HOMES: i64 = 4;
      let spilled = i64::try_from(n.checked_sub(self.regs().len())?).ok()?;
      let homes = if self.is_win64() { HOMES } else { 0 };
      Some((1 + homes + spilled) * WORD)
   }

   const fn args(self) -> std::ops::Range<usize> {
      0..self.regs().len() + ARGS_ON_STACK
   }

   fn keeps(self, reg: Register) -> bool {
      use Register::{
         R12,
         R13,
         R14,
         R15,
         RBP,
         RBX,
         RDI,
         RSI,
      };
      const FIRST_KEPT_VECTOR: usize = 6;
      match reg {
         RBX | RBP | R12 | R13 | R14 | R15 => true,
         RDI | RSI => self.is_win64(),
         _ => self.is_win64() && reg.is_zmm() && (FIRST_KEPT_VECTOR..16).contains(&reg.number()),
      }
   }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Val {
   Arg(usize),
   Field(usize, i64),
   FieldAddr(usize, i64),
   Frame(i64),
   Addr(u64),
   Imm(u64),
   Ret(usize),
}

pub struct Call {
   pub target: Option<usize>,
   pub index:  usize,
   wholes:     Vec<Option<Val>>,
   floats:     Vec<Option<Val>>,
}

impl Call {
   pub fn int(&self, n: usize) -> Option<Val> {
      *self.wholes.get(n)?
   }

   pub fn wholes(&self) -> &[Option<Val>] {
      &self.wholes
   }

   pub fn floats(&self) -> &[Option<Val>] {
      &self.floats
   }
}

pub struct Copy {
   pub src:   Option<Val>,
   pub len:   Option<Val>,
   pub index: usize,
}

pub struct Compare {
   pub value: Option<Val>,
   pub size:  usize,
   pub imm:   Option<u64>,
   pub index: usize,
}

pub struct Store {
   pub base:  Option<Val>,
   pub disp:  i64,
   pub size:  usize,
   pub value: u64,
   pub index: usize,
}

#[derive(Default)]
pub struct Flow {
   pub calls:    Vec<Call>,
   pub compares: Vec<Compare>,
   pub copies:   Vec<Copy>,
   pub stores:   Vec<Store>,
}

pub fn is_call(insn: &Instruction) -> bool {
   use FlowControl::{
      Call,
      IndirectCall,
   };
   matches!(insn.flow_control(), Call | IndirectCall)
}

fn leaves(insn: &Instruction) -> bool {
   use FlowControl::{
      IndirectBranch,
      Return,
      UnconditionalBranch,
   };
   matches!(
      insn.flow_control(),
      UnconditionalBranch | IndirectBranch | Return
   )
}

fn branch_target(insn: &Instruction) -> Option<u64> {
   use FlowControl::{
      ConditionalBranch,
      UnconditionalBranch,
   };
   let branches = matches!(insn.flow_control(), ConditionalBranch | UnconditionalBranch);
   branches.then(|| insn.near_branch_target())
}

fn same_register_twice(insn: &Instruction) -> bool {
   let registers = [insn.op0_kind(), insn.op1_kind()] == [OpKind::Register; 2];
   registers && insn.op0_register() == insn.op1_register()
}

pub fn callee(ix: &CodeMap<'_>, insn: &Instruction) -> Option<usize> {
   let address = |at: u64| usize::try_from(at).ok();
   match insn.flow_control() {
      FlowControl::Call => {
         let target = address(insn.near_branch_target())?;
         ix.image.is_made_of_code(target).then_some(target)
      },
      FlowControl::IndirectCall if insn.is_ip_rel_memory_operand() => {
         ix.code_at(address(insn.ip_rel_memory_address())?)
      },
      _ => None,
   }
}

pub fn decode(ix: &CodeMap<'_>, func: Func<'_>) -> Option<Vec<Instruction>> {
   let code = ix.image.read(func.start, func.size())?;
   let mut decoder = Decoder::with_ip(64, code, func.start as u64, iced::DecoderOptions::NONE);
   Some(decoder.iter().collect())
}

pub struct Body {
   pub code: Vec<Instruction>,
   frame:    Frame,
   abi:      Abi,
}

impl Body {
   pub fn new(ix: &CodeMap<'_>, abi: Abi, func: Func<'_>) -> Option<Self> {
      let code = decode(ix, func)?;
      Some(Self {
         frame: Frame::of(&code),
         code,
         abi,
      })
   }

   pub fn at(ix: &CodeMap<'_>, abi: Abi, at: impl TryInto<usize>) -> Option<Self> {
      let func = ix.function(at.try_into().ok()?)?;
      Self::new(ix, abi, func)
   }

   pub fn site(&self, call: &Call) -> Found<usize> {
      let site = self.code[call.index].ip();
      usize::try_from(site).map_err(|_| format!("{site:#x} is no address here"))
   }

   pub fn slot(&self, n: usize) -> Option<i64> {
      let insn = self.code.get(n)?;
      let base = match insn.memory_base() {
         Register::RSP => -self.frame.depth(n)?,
         Register::RBP => self.frame.rbp?,
         _ => return None,
      };
      let in_memory = insn.op_kinds().any(|kind| kind == OpKind::Memory);
      (in_memory && insn.memory_index() == Register::None)
         .then(|| base + insn.memory_displacement64().cast_signed())
   }

   pub fn flow(&self, ix: &CodeMap<'_>) -> Flow {
      let mut walk = Walk {
         ix,
         body: self,
         state: State::entering(self.abi),
         joins: HashMap::new(),
         info: iced::InstructionInfoFactory::new(),
         found: Flow::default(),
      };
      let mut left = false;
      for (index, insn) in self.code.iter().enumerate() {
         if left && let Some(joined) = walk.joins.remove(&insn.ip()) {
            walk.state = joined;
         }
         left = leaves(insn);
         walk.pass(index, insn);
      }
      walk.found
   }
}

#[derive(Clone)]
struct State {
   regs:  HashMap<Register, Val>,
   slots: HashMap<i64, Val>,
}

fn put<K: Eq + Hash>(held: &mut HashMap<K, Val>, at: K, value: Option<Val>) {
   match value {
      Some(value) => held.insert(at, value),
      None => held.remove(&at),
   };
}

impl State {
   fn entering(abi: Abi) -> Self {
      let regs = abi.regs().iter().enumerate();
      let slots = abi
         .args()
         .filter_map(|n| Some((abi.stack(n)?, Val::Arg(n))));
      Self {
         regs:  regs.map(|(n, &reg)| (reg, Val::Arg(n))).collect(),
         slots: slots.collect(),
      }
   }

   fn agree_with(&mut self, other: &Self) {
      self
         .regs
         .retain(|reg, held| other.regs.get(reg) == Some(held));
      self
         .slots
         .retain(|slot, held| other.slots.get(slot) == Some(held));
   }

   fn reg(&self, reg: Register) -> Option<Val> {
      self.regs.get(&reg.full_register()).copied()
   }

   fn slot(&self, slot: i64) -> Option<Val> {
      self.slots.get(&slot).copied()
   }

   fn field(&self, insn: &Instruction, held: fn(usize, i64) -> Val) -> Option<Val> {
      match self.reg(insn.memory_base())? {
         Val::Arg(arg) if insn.memory_index() == Register::None => {
            Some(held(arg, insn.memory_displacement64().cast_signed()))
         },
         _ => None,
      }
   }
}

struct Walk<'a> {
   ix:    &'a CodeMap<'a>,
   body:  &'a Body,
   state: State,
   joins: HashMap<u64, State>,
   info:  iced::InstructionInfoFactory,
   found: Flow,
}

impl Walk<'_> {
   fn pass(&mut self, index: usize, insn: &Instruction) {
      if let Some(target) = branch_target(insn).filter(|&target| target > insn.ip()) {
         let state = &self.state;
         let join = self.joins.entry(target);
         join
            .and_modify(|joined| joined.agree_with(state))
            .or_insert_with(|| state.clone());
      }
      if is_call(insn) {
         self.call(index, insn);
         return;
      }
      let moves = matches!(insn.mnemonic(), Mnemonic::Movsb | Mnemonic::Movsq);
      if moves && insn.has_rep_prefix() {
         self.found.copies.push(Copy {
            src: self.state.reg(Register::RSI),
            len: self.state.reg(Register::RCX),
            index,
         });
      }
      self.compare(index, insn);
      let result = self.result(index, insn);
      self.store(index, insn);
      self.write(index, insn, result);
      if leaves(insn) {
         self.lose_volatile();
      }
   }

   fn lose_volatile(&mut self) {
      let abi = self.body.abi;
      self.state.regs.retain(|&reg, _| abi.keeps(reg));
   }

   fn call(&mut self, index: usize, insn: &Instruction) {
      let (abi, state) = (self.body.abi, &self.state);
      let depth = self.body.frame.depth(index);
      let int = |n: usize| {
         match abi.stack(n) {
            Some(at) => state.slot(at - WORD - depth?),
            None => state.reg(abi.reg(n)),
         }
      };
      let float = |n: u32| state.reg(Register::XMM0 + n);
      let wholes = abi.args().map(int).collect::<Vec<_>>();
      let floats = if abi.is_win64() {
         let (in_regs, spilled) = wholes.split_at(abi.regs().len());
         let vectors = (0..).zip(in_regs).map(|(n, _)| float(n));
         vectors.chain(spilled.iter().copied()).collect()
      } else {
         (0..FLOATS).map(float).collect()
      };
      let handle = match wholes[0] {
         Some(Val::Ret(call)) => call,
         _ => self.found.calls.len(),
      };
      self.found.calls.push(Call {
         target: callee(self.ix, insn),
         index,
         wholes,
         floats,
      });
      self.lose_volatile();
      self.state.regs.insert(Register::RAX, Val::Ret(handle));
   }

   fn operand(&self, index: usize, insn: &Instruction, op: u32) -> Option<Val> {
      match insn.op_kind(op) {
         OpKind::Register => self.state.reg(insn.op_register(op)),
         OpKind::Memory => {
            let field = || self.state.field(insn, Val::Field);
            let slot = self.body.slot(index);
            slot.map_or_else(field, |slot| self.state.slot(slot))
         },
         _ => insn.try_immediate(op).ok().map(Val::Imm),
      }
   }

   fn compare(&mut self, index: usize, insn: &Instruction) {
      let imm = match insn.mnemonic() {
         Mnemonic::Cmp => {
            match insn.try_immediate(1) {
               Ok(imm) => Some(imm),
               Err(_) => return,
            }
         },
         Mnemonic::Test if same_register_twice(insn) => None,
         _ => return,
      };
      let size = match insn.op0_kind() {
         OpKind::Memory => insn.memory_size().size(),
         _ => insn.op0_register().size(),
      };
      self.found.compares.push(Compare {
         value: self.operand(index, insn, 0),
         size,
         imm,
         index,
      });
   }

   fn result(&self, index: usize, insn: &Instruction) -> Option<Val> {
      use Mnemonic::{
         Cmove,
         Cmovne,
         Lea,
         Mov,
         Movaps,
         Movd,
         Movq,
         Movss,
         Movups,
         Movzx,
         Pop,
         Push,
         Xor,
      };
      match insn.mnemonic() {
         Mov | Movzx | Movss | Movq | Movd | Movaps | Movups if insn.op_count() == 2 => {
            self.operand(index, insn, 1)
         },
         Cmove | Cmovne if self.state.reg(insn.op0_register()) == Some(Val::Imm(0)) => {
            self.operand(index, insn, 1)
         },
         Lea if insn.is_ip_rel_memory_operand() => Some(Val::Addr(insn.ip_rel_memory_address())),
         Lea => {
            let slot = self.body.slot(index).map(Val::Frame);
            slot.or_else(|| self.state.field(insn, Val::FieldAddr))
         },
         Xor if same_register_twice(insn) => Some(Val::Imm(0)),
         Push => self.operand(index, insn, 0),
         Pop => self.state.slot(-self.body.frame.depth(index)?),
         _ => None,
      }
   }

   fn store(&mut self, index: usize, insn: &Instruction) {
      let sets = matches!(
         insn.mnemonic(),
         Mnemonic::And | Mnemonic::Or | Mnemonic::Mov
      );
      let in_object = insn.op0_kind() == OpKind::Memory
         && insn.memory_index() == Register::None
         && self.body.slot(index).is_none();
      if !sets || !in_object {
         return;
      }
      let Some(Val::Imm(imm)) = self.operand(index, insn, 1) else {
         return;
      };
      self.found.stores.push(Store {
         base: self.state.reg(insn.memory_base()),
         disp: insn.memory_displacement64().cast_signed(),
         size: insn.memory_size().size(),
         value: match insn.mnemonic() {
            Mnemonic::And => 0,
            Mnemonic::Or => u64::MAX,
            _ => imm,
         },
         index,
      });
   }

   fn write(&mut self, index: usize, insn: &Instruction, result: Option<Val>) {
      for used in self.info.info(insn).used_registers() {
         if matches!(used.access(), OpAccess::Write | OpAccess::ReadWrite) {
            self.state.regs.remove(&used.register().full_register());
         }
      }
      if insn.mnemonic() == Mnemonic::Push {
         if let Some(depth) = self.body.frame.depth(index) {
            put(&mut self.state.slots, -depth - WORD, result);
         }
         return;
      }
      if matches!(insn.mnemonic(), Mnemonic::Cmp | Mnemonic::Test) {
         return;
      }
      match (insn.op0_kind(), self.body.slot(index)) {
         (OpKind::Register, _) if result.is_some() => {
            put(
               &mut self.state.regs,
               insn.op0_register().full_register(),
               result,
            );
         },
         (OpKind::Memory, Some(slot)) => put(&mut self.state.slots, slot, result),
         _ => {},
      }
   }
}

#[derive(Default)]
struct Frame {
   depths:   Vec<Option<i64>>,
   rbp:      Option<i64>,
   branched: bool,
   branches: HashMap<u64, i64>,
   deepest:  i64,
   probed:   Option<i64>,
}

impl Frame {
   fn of(code: &[Instruction]) -> Self {
      let mut frame = Self::default();
      let mut depth = Some(0);
      for insn in code {
         frame.depths.push(depth);
         frame.anchor(insn, depth);
         let target = branch_target(insn);
         frame.branched |= target.is_some();
         if let Some((target, depth)) = target.zip(depth) {
            frame.deepest = frame.deepest.max(depth);
            frame.branches.entry(target).or_insert(depth);
         }
         depth = frame.after(insn, depth);
         if leaves(insn) {
            let next = frame.branches.get(&insn.next_ip());
            depth = Some(next.copied().unwrap_or(frame.deepest));
         }
      }
      frame
   }

   fn depth(&self, index: usize) -> Option<i64> {
      self.depths.get(index).copied().flatten()
   }

   fn after(&mut self, insn: &Instruction, depth: Option<i64>) -> Option<i64> {
      let constant = matches!(
         insn.op1_kind(),
         OpKind::Immediate8to64 | OpKind::Immediate32to64 | OpKind::Immediate32
      );
      let constant = constant.then(|| insn.immediate(1).cast_signed());
      let probed = self.probed;
      let into = insn.op0_register();
      if matches!(into, Register::EAX | Register::RAX) {
         self.probed = constant.filter(|_| insn.mnemonic() == Mnemonic::Mov);
      }
      let by = match insn.mnemonic() {
         Mnemonic::Push => WORD,
         Mnemonic::Pop => -WORD,
         _ if into != Register::RSP => 0,
         Mnemonic::Sub if insn.op1_register() == Register::RAX => probed?,
         Mnemonic::Sub => constant?,
         Mnemonic::Add => -constant?,
         _ => return None,
      };
      Some(depth? + by)
   }

   fn anchor(&mut self, insn: &Instruction, depth: Option<i64>) {
      if self.branched || self.rbp.is_some() || insn.op0_register() != Register::RBP {
         return;
      }
      let above = match insn.mnemonic() {
         Mnemonic::Mov if insn.op1_register() == Register::RSP => 0,
         Mnemonic::Lea
            if insn.memory_base() == Register::RSP && insn.memory_index() == Register::None =>
         {
            insn.memory_displacement64().cast_signed()
         },
         _ => return,
      };
      self.rbp = depth.map(|depth| above - depth);
   }
}
