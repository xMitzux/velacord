use std::collections::{
   HashMap,
   hash_map::Entry,
};

use iced_x86::{
   Decoder,
   DecoderOptions,
   FlowControl,
   Instruction,
   InstructionInfoFactory,
   Mnemonic,
   OpAccess,
   OpKind,
   Register,
};
use phoenix_hook::x86;

use crate::{
   Found,
   index::{
      Func,
      Index,
      Isa,
   },
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Abi {
   regs:       &'static [Register],
   saved:      &'static [Register],
   shadow:     i64,
   positional: bool,
}

const WIN64: Abi = Abi {
   regs:       x86::Abi::Win64.arg_regs(),
   saved:      &[
      Register::RBX,
      Register::RBP,
      Register::RDI,
      Register::RSI,
      Register::R12,
      Register::R13,
      Register::R14,
      Register::R15,
      Register::ZMM6,
      Register::ZMM7,
      Register::ZMM8,
      Register::ZMM9,
      Register::ZMM10,
      Register::ZMM11,
      Register::ZMM12,
      Register::ZMM13,
      Register::ZMM14,
      Register::ZMM15,
   ],
   shadow:     32,
   positional: true,
};

const SYSV: Abi = Abi {
   regs:       x86::Abi::SysV.arg_regs(),
   saved:      &[
      Register::RBX,
      Register::RBP,
      Register::R12,
      Register::R13,
      Register::R14,
      Register::R15,
   ],
   shadow:     0,
   positional: false,
};

const FLOATS: [Register; 8] = [
   Register::XMM0,
   Register::XMM1,
   Register::XMM2,
   Register::XMM3,
   Register::XMM4,
   Register::XMM5,
   Register::XMM6,
   Register::XMM7,
];

const STACK_ARGS: usize = 20;

impl Abi {
   pub fn of(isa: Isa) -> Found<Self> {
      match isa {
         Isa::X86_64 { win64: true } => Ok(WIN64),
         Isa::X86_64 { win64: false } => Ok(SYSV),
         _ => Err("not x86-64 code".to_owned()),
      }
   }

   pub fn reg(self, n: usize) -> Register {
      self.regs.get(n).copied().unwrap_or(Register::None)
   }

   pub const fn regs(self) -> &'static [Register] {
      self.regs
   }

   pub fn stack(self, n: usize) -> Option<i64> {
      let k = i64::try_from(n.checked_sub(self.regs.len())?).ok()?;
      Some(8 + self.shadow + 8 * k)
   }

   fn int(self, n: usize, depth: Option<i64>, state: &State) -> Option<Val> {
      if let Some(&reg) = self.regs.get(n) {
         return state.regs.get(&reg).copied();
      }
      let at = self.stack(n)? - 8 - depth?;
      state.slots.get(&at).copied()
   }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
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
   pub index:  usize,
   pub target: Option<usize>,
   ints:       Vec<Option<Val>>,
   floats:     Vec<Option<Val>>,
}

impl Call {
   pub fn int(&self, n: usize) -> Option<Val> {
      self.ints.get(n).copied().flatten()
   }

   pub fn ints(&self) -> &[Option<Val>] {
      &self.ints
   }

   pub fn floats(&self) -> &[Option<Val>] {
      &self.floats
   }
}

pub struct Copy {
   pub index: usize,
   pub src:   Option<Val>,
   pub len:   Option<Val>,
}

pub struct Compare {
   pub index: usize,
   pub value: Option<Val>,
   pub imm:   Option<u64>,
   pub size:  usize,
}

pub struct Store {
   pub index:  usize,
   pub base:   Option<Val>,
   pub offset: i64,
   pub value:  u64,
   pub size:   usize,
}

#[derive(Default)]
pub struct Flow {
   pub calls:    Vec<Call>,
   pub copies:   Vec<Copy>,
   pub compares: Vec<Compare>,
   pub stores:   Vec<Store>,
}

#[derive(Clone, Default)]
struct State {
   regs:  HashMap<Register, Val>,
   slots: HashMap<i64, Val>,
}

impl State {
   fn join(&mut self, other: &Self) {
      self.regs.retain(|reg, val| other.regs.get(reg) == Some(val));
      self.slots.retain(|slot, val| other.slots.get(slot) == Some(val));
   }
}

pub struct Body {
   pub code: Vec<Instruction>,
   depth:    Vec<Option<i64>>,
   rbp:      Option<i64>,
   abi:      Abi,
}

pub fn callee(ix: &Index<'_>, insn: &Instruction) -> Option<usize> {
   let target = match insn.flow_control() {
      FlowControl::Call => usize::try_from(insn.near_branch_target()).ok()?,
      FlowControl::IndirectCall if insn.is_ip_rel_memory_operand() => {
         ix.image
            .read_usize(usize::try_from(insn.ip_rel_memory_address()).ok()?)?
      },
      _ => return None,
   };
   ix.image.is_code(target).then_some(target)
}

pub fn decode(ix: &Index<'_>, func: Func<'_>) -> Option<Vec<Instruction>> {
   let bytes = ix.image.read(func.start, func.size())?;
   Some(
      Decoder::with_ip(64, bytes, func.start as u64, DecoderOptions::NONE)
         .into_iter()
         .collect(),
   )
}

pub fn is_call(insn: &Instruction) -> bool {
   matches!(
      insn.flow_control(),
      FlowControl::Call | FlowControl::IndirectCall
   )
}

impl Body {
   pub fn new(ix: &Index<'_>, abi: Abi, func: Func<'_>) -> Option<Self> {
      let code = decode(ix, func)?;
      let (depth, rbp) = depths(&code);
      Some(Self {
         code,
         depth,
         rbp,
         abi,
      })
   }

   pub fn at(ix: &Index<'_>, abi: Abi, at: impl TryInto<usize>) -> Option<Self> {
      Self::new(ix, abi, ix.function(at.try_into().ok()?)?)
   }

   pub fn slot(&self, n: usize) -> Option<i64> {
      let insn = self.code.get(n)?;
      let memory = (0..insn.op_count()).any(|op| insn.op_kind(op) == OpKind::Memory);
      if !memory || insn.memory_index() != Register::None {
         return None;
      }
      let disp = insn.memory_displacement64().cast_signed();
      match insn.memory_base() {
         Register::RSP => Some(disp - (*self.depth.get(n)?)?),
         Register::RBP => Some(self.rbp? + disp),
         _ => None,
      }
   }

   #[expect(clippy::too_many_lines, reason = "one pass over each instruction kind")]
   pub fn flow(&self, ix: &Index<'_>) -> Flow {
      let abi = self.abi;
      let mut state = State::default();
      for (n, &reg) in abi.regs.iter().enumerate() {
         state.regs.insert(reg, Val::Arg(n));
      }
      for n in abi.regs.len()..abi.regs.len() + STACK_ARGS {
         if let Some(at) = abi.stack(n) {
            state.slots.insert(at, Val::Arg(n));
         }
      }
      let mut flow = Flow::default();
      let mut info = InstructionInfoFactory::new();
      let mut incoming = HashMap::<u64, State>::new();
      let mut exited = false;
      for (n, insn) in self.code.iter().enumerate() {
         if exited && let Some(joined) = incoming.remove(&insn.ip()) {
            state = joined;
         }
         exited = matches!(
            insn.flow_control(),
            FlowControl::UnconditionalBranch | FlowControl::IndirectBranch | FlowControl::Return
         );
         if matches!(
            insn.flow_control(),
            FlowControl::ConditionalBranch | FlowControl::UnconditionalBranch
         ) && insn.near_branch_target() > insn.ip()
         {
            match incoming.entry(insn.near_branch_target()) {
               Entry::Occupied(mut known) => known.get_mut().join(&state),
               Entry::Vacant(slot) => {
                  slot.insert(state.clone());
               },
            }
         }
         let depth = self.depth.get(n).copied().flatten();
         let slot = self.slot(n);
         let read = |state: &State, op: u32| -> Option<Val> {
            match insn.op_kind(op) {
               OpKind::Register => {
                  state
                     .regs
                     .get(&insn.op_register(op).full_register())
                     .copied()
               },
               OpKind::Memory => {
                  if let Some(slot) = slot {
                     return state.slots.get(&slot).copied();
                  }
                  match state.regs.get(&insn.memory_base().full_register()) {
                     Some(&Val::Arg(arg))
                        if insn.memory_index() == Register::None
                           && !insn.is_ip_rel_memory_operand() =>
                     {
                        Some(Val::Field(arg, insn.memory_displacement64().cast_signed()))
                     },
                     _ => None,
                  }
               },
               OpKind::Immediate8
               | OpKind::Immediate16
               | OpKind::Immediate32
               | OpKind::Immediate64
               | OpKind::Immediate8to16
               | OpKind::Immediate8to32
               | OpKind::Immediate8to64
               | OpKind::Immediate32to64 => Some(Val::Imm(insn.immediate(op))),
               _ => None,
            }
         };
         if is_call(insn) {
            let ints: Vec<Option<Val>> = (0..abi.regs.len() + STACK_ARGS)
               .map(|arg| abi.int(arg, depth, &state))
               .collect();
            let floats = if abi.positional {
               (0..abi.regs.len() + STACK_ARGS)
                  .map(|arg| {
                     FLOATS
                        .get(arg)
                        .filter(|_| arg < abi.regs.len())
                        .map_or_else(
                           || abi.int(arg, depth, &state),
                           |reg| state.regs.get(&reg.full_register()).copied(),
                        )
                  })
                  .collect()
            } else {
               FLOATS
                  .iter()
                  .map(|reg| state.regs.get(&reg.full_register()).copied())
                  .collect()
            };
            let returned = match ints.first() {
               Some(&Some(Val::Ret(handle))) => Val::Ret(handle),
               _ => Val::Ret(flow.calls.len()),
            };
            flow.calls.push(Call {
               index: n,
               target: callee(ix, insn),
               ints,
               floats,
            });
            state.regs.retain(|reg, _| abi.saved.contains(reg));
            state.regs.insert(Register::RAX, returned);
            continue;
         }
         let mnemonic = insn.mnemonic();
         if insn.has_rep_prefix() && matches!(mnemonic, Mnemonic::Movsb | Mnemonic::Movsq) {
            flow.copies.push(Copy {
               index: n,
               src:   state.regs.get(&Register::RSI).copied(),
               len:   state.regs.get(&Register::RCX).copied(),
            });
         }
         let size = insn.memory_size().size();
         match mnemonic {
            Mnemonic::Cmp if !matches!(insn.op1_kind(), OpKind::Register | OpKind::Memory) => {
               flow.compares.push(Compare {
                  index: n,
                  value: read(&state, 0),
                  imm:   Some(insn.immediate(1)),
                  size:  if insn.op0_kind() == OpKind::Memory {
                     size
                  } else {
                     insn.op0_register().size()
                  },
               });
            },
            Mnemonic::Test
               if insn.op0_kind() == OpKind::Register
                  && insn.op1_kind() == OpKind::Register
                  && insn.op0_register() == insn.op1_register() =>
            {
               flow.compares.push(Compare {
                  index: n,
                  value: read(&state, 0),
                  imm:   None,
                  size:  insn.op0_register().size(),
               });
            },
            _ => {},
         }
         let value = match mnemonic {
            Mnemonic::Mov
            | Mnemonic::Movzx
            | Mnemonic::Movss
            | Mnemonic::Movq
            | Mnemonic::Movd
            | Mnemonic::Movaps
            | Mnemonic::Movups
               if insn.op_count() == 2 =>
            {
               read(&state, 1)
            },
            Mnemonic::Lea if insn.is_ip_rel_memory_operand() => {
               Some(Val::Addr(insn.ip_rel_memory_address()))
            },
            Mnemonic::Lea => {
               slot.map(Val::Frame).or_else(|| {
                  match state.regs.get(&insn.memory_base().full_register()) {
                     Some(&Val::Arg(arg)) if insn.memory_index() == Register::None => {
                        Some(Val::FieldAddr(
                           arg,
                           insn.memory_displacement64().cast_signed(),
                        ))
                     },
                     _ => None,
                  }
               })
            },
            Mnemonic::Xor
               if insn.op0_kind() == OpKind::Register
                  && insn.op1_kind() == OpKind::Register
                  && insn.op0_register() == insn.op1_register() =>
            {
               Some(Val::Imm(0))
            },
            Mnemonic::Cmove | Mnemonic::Cmovne
               if state.regs.get(&insn.op0_register().full_register()) == Some(&Val::Imm(0)) =>
            {
               read(&state, 1)
            },
            Mnemonic::Push => read(&state, 0),
            Mnemonic::Pop => depth.and_then(|d| state.slots.get(&-d).copied()),
            _ => None,
         };
         if matches!(mnemonic, Mnemonic::And | Mnemonic::Or | Mnemonic::Mov)
            && insn.op0_kind() == OpKind::Memory
            && slot.is_none()
            && insn.memory_index() == Register::None
            && let Some(Val::Imm(imm)) = read(&state, 1)
         {
            flow.stores.push(Store {
               index: n,
               base: state.regs.get(&insn.memory_base().full_register()).copied(),
               offset: insn.memory_displacement64().cast_signed(),
               value: match mnemonic {
                  Mnemonic::And => 0,
                  Mnemonic::Or => u64::MAX,
                  _ => imm,
               },
               size,
            });
         }
         for used in info.info(insn).used_registers() {
            if matches!(used.access(), OpAccess::Write | OpAccess::ReadWrite) {
               state.regs.remove(&used.register().full_register());
            }
         }
         if insn.op0_kind() == OpKind::Register
            && !matches!(mnemonic, Mnemonic::Cmp | Mnemonic::Test | Mnemonic::Push)
            && let Some(value) = value
         {
            state
               .regs
               .insert(insn.op0_register().full_register(), value);
         }
         if insn.op0_kind() == OpKind::Memory
            && let Some(slot) = slot
            && !matches!(mnemonic, Mnemonic::Cmp | Mnemonic::Test)
         {
            match value {
               Some(value) => state.slots.insert(slot, value),
               None => state.slots.remove(&slot),
            };
         }
         if mnemonic == Mnemonic::Push
            && let Some(depth) = depth
         {
            match value {
               Some(value) => state.slots.insert(-depth - 8, value),
               None => state.slots.remove(&(-depth - 8)),
            };
         }
         if matches!(
            insn.flow_control(),
            FlowControl::UnconditionalBranch | FlowControl::IndirectBranch | FlowControl::Return
         ) {
            state.regs.retain(|reg, _| abi.saved.contains(reg));
         }
      }
      flow
   }
}

fn depths(code: &[Instruction]) -> (Vec<Option<i64>>, Option<i64>) {
   let mut out = Vec::with_capacity(code.len());
   let mut depth = Some(0i64);
   let mut body = 0i64;
   let mut targets = HashMap::new();
   let mut probe = None;
   let mut rbp = None;
   let mut branched = false;
   let mut exited = false;
   for insn in code {
      if exited {
         depth = Some(targets.get(&insn.ip()).copied().unwrap_or(body));
      }
      out.push(depth);
      let imm = || {
         matches!(
            insn.op1_kind(),
            OpKind::Immediate8to64 | OpKind::Immediate32to64 | OpKind::Immediate32
         )
         .then(|| insn.immediate(1).cast_signed())
      };
      let writes_rsp = insn.op0_kind() == OpKind::Register && insn.op0_register() == Register::RSP;
      depth = match insn.mnemonic() {
         Mnemonic::Push => depth.map(|d| d + 8),
         Mnemonic::Pop => depth.map(|d| d - 8),
         Mnemonic::Sub if writes_rsp => {
            let by = imm().or_else(|| {
               (insn.op1_kind() == OpKind::Register && insn.op1_register() == Register::RAX)
                  .then_some(probe)
                  .flatten()
            });
            depth.zip(by).map(|(d, by)| d + by)
         },
         Mnemonic::Add if writes_rsp => depth.zip(imm()).map(|(d, by)| d - by),
         _ if writes_rsp => None,
         _ => depth,
      };
      if insn.op0_kind() == OpKind::Register
         && matches!(insn.op0_register(), Register::EAX | Register::RAX)
      {
         probe = (insn.mnemonic() == Mnemonic::Mov).then(imm).flatten();
      }
      if !branched && rbp.is_none() && insn.op0_register() == Register::RBP {
         rbp = match insn.mnemonic() {
            Mnemonic::Lea
               if insn.memory_base() == Register::RSP && insn.memory_index() == Register::None =>
            {
               out.last()
                  .copied()
                  .flatten()
                  .map(|d| insn.memory_displacement64().cast_signed() - d)
            },
            Mnemonic::Mov
               if insn.op1_kind() == OpKind::Register && insn.op1_register() == Register::RSP =>
            {
               out.last().copied().flatten().map(|d| -d)
            },
            _ => None,
         };
      }
      match insn.flow_control() {
         FlowControl::ConditionalBranch | FlowControl::UnconditionalBranch => {
            branched = true;
            if let Some(d) = out.last().copied().flatten() {
               body = body.max(d);
               targets.entry(insn.near_branch_target()).or_insert(d);
            }
         },
         _ => {},
      }
      exited = matches!(
         insn.flow_control(),
         FlowControl::UnconditionalBranch | FlowControl::IndirectBranch | FlowControl::Return
      );
   }
   (out, rbp)
}
