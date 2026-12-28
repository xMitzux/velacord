use iced_x86::{
   Decoder,
   DecoderOptions,
   FlowControl,
   Instruction,
   InstructionInfoFactory,
   InstructionInfoOptions,
   Mnemonic,
   OpAccess,
   OpKind,
   Register,
};
use phoenix_hook::image::Image;

use super::{
   Detail,
   Native,
   Op,
   Reg,
   Step,
   Value,
};
use crate::index::Place;

const SP: Reg = 4;
const FP: Reg = 5;
const WORD: isize = 8;

pub(super) fn decode(
   image: &Image<'_>,
   code: &[u8],
   start: usize,
   limit: usize,
   detail: Detail,
   steps: &mut Vec<Step>,
) {
   const USUAL: usize = 4;
   let mut decoder = Decoder::with_ip(64, code, start as u64, DecoderOptions::NONE);
   let mut insn = Instruction::default();
   let mut factory = InstructionInfoFactory::new();
   let mut stack = Stack::default();
   steps.reserve(limit.min(code.len() / USUAL + 1));
   while steps.len() < limit && decoder.can_decode() {
      decoder.decode_out(&mut insn);
      if insn.is_invalid() {
         return;
      }
      let op = lower(image, &insn, stack.pushed);
      let moved = stack.moved_by(&insn);
      let opens = steps.len() == 1 && op == FRAME && image.read(steps[0].at, 1) == Some(&PUSH_FP);
      let writes = match detail {
         Detail::Everything => written(&mut factory, &insn),
         Detail::WithoutWrites => 0,
      };
      steps.push(Step {
         at: address(insn.ip()),
         len: insn.len().to_le_bytes()[0],
         op: stack
            .frame
            .map_or(op, |frame| op.rebased(FP, SP, frame.depth)),
         writeback: moved.map(|by| (SP, by)),
         writes,
         native: Native::X86(insn.mnemonic()),
      });
      stack.pass(&insn, op, moved);
      if opens {
         stack.frame = Some(Frame::default());
      }
   }
}

#[expect(
   clippy::cast_possible_truncation,
   reason = "only hosts with 64-bit addresses decode x86-64"
)]
const fn address(at: u64) -> usize {
   at as usize
}

const fn signed(number: u64) -> isize {
   address(number).cast_signed()
}

fn gpr(register: Register) -> Option<Reg> {
   let full = register.full_register();
   let number = full.is_gpr64().then(|| full.number())?;
   Reg::try_from(number).ok()
}

fn sets(insn: &Instruction) -> Register {
   if insn.op0_kind() == OpKind::Register {
      insn.op0_register()
   } else {
      Register::None
   }
}

fn written(factory: &mut InstructionInfoFactory, insn: &Instruction) -> u32 {
   let info = factory.info_options(insn, InstructionInfoOptions::NO_MEMORY_USAGE);
   let used = info.used_registers().iter();
   let changed = used.filter(|used| {
      matches!(
         used.access(),
         OpAccess::Write | OpAccess::CondWrite | OpAccess::ReadWrite | OpAccess::ReadCondWrite
      )
   });
   let changed = changed.filter_map(|used| gpr(used.register()));
   changed.fold(0, |writes, reg| writes | 1 << reg) & !(1 << SP)
}

fn lower(image: &Image<'_>, insn: &Instruction, pushed: Option<u64>) -> Op {
   let global = insn
      .is_ip_rel_memory_operand()
      .then(|| address(insn.ip_rel_memory_address()));
   let near = || Some(address(insn.near_branch_target())).filter(|&target| target != 0);
   let behind_global = || global.and_then(|slot| image.read_usize(slot));
   let in_code = |target: &usize| image.is_code(*target);
   let lowered = match insn.flow_control() {
      FlowControl::Return => Some(Op::Ret),
      FlowControl::ConditionalBranch => near().map(Op::Branch),
      FlowControl::UnconditionalBranch => near().map(Op::Jump),
      FlowControl::IndirectBranch => behind_global().filter(in_code).map(Op::Jump),
      FlowControl::Call | FlowControl::IndirectCall => {
         near().or_else(behind_global).filter(in_code).map(Op::Call)
      },
      _ => lower_plain(insn, global, pushed),
   };
   lowered.unwrap_or(Op::Other)
}

fn number(insn: &Instruction) -> Option<u64> {
   let kind = insn.op1_kind();
   let is_read = kind != OpKind::Immediate8to16;
   is_read.then(|| insn.try_immediate(1).ok())?
}

fn place(insn: &Instruction) -> Option<Place> {
   Some(Place {
      base:   gpr(insn.memory_base())?,
      offset: signed(insn.memory_displacement64()),
      size:   insn.memory_size().size().min(8).to_le_bytes()[0],
   })
}

fn lower_plain(insn: &Instruction, global: Option<usize>, pushed: Option<u64>) -> Option<Op> {
   use Mnemonic as M;
   use OpKind::{
      Memory,
      Register as Gpr,
   };
   let reg = || gpr(sets(insn));
   let indexed = || insn.memory_index() != Register::None;
   let operands = (insn.op0_kind(), insn.op1_kind());
   if insn.has_lock_prefix() && !indexed() {
      let Place { base, offset, .. } = place(insn)?;
      return Some(Op::Atomic { base, offset });
   }
   match insn.mnemonic() {
      M::Mov | M::Movzx | M::Movsx | M::Movsxd => moved(insn, global),
      M::Lea => {
         let reg = reg()?;
         if let Some(target) = global {
            return Some(Op::Addr { reg, target });
         }
         let Place { base, offset, .. } = place(insn).filter(|_| !indexed())?;
         Some(Op::Offset { reg, base, offset })
      },
      M::Add
         if operands.0 == Gpr
            && let Some(by) = number(insn) =>
      {
         let reg = reg().filter(|&reg| reg != SP)?;
         Some(Op::Offset {
            reg,
            base: reg,
            offset: signed(by),
         })
      },
      M::Cmp if operands.0 == Gpr => {
         Some(Op::Cmp {
            reg:   reg()?,
            value: number(insn)?,
         })
      },
      kind @ (M::Cmp | M::Test) if operands.0 == Memory && global.is_none() && !indexed() => {
         let (Place { base, offset, size }, value) = (place(insn)?, number(insn)?);
         Some(if kind == M::Cmp {
            Op::CmpMem {
               base,
               offset,
               size,
               value,
            }
         } else {
            Op::TestMem {
               base,
               offset,
               size,
               value,
            }
         })
      },
      M::Xor if operands == (Gpr, Gpr) && insn.op0_register() == insn.op1_register() => {
         Some(Op::Imm {
            reg:   reg()?,
            value: 0,
         })
      },
      M::Pop if operands.0 == Gpr => {
         Some(Op::Imm {
            reg:   reg()?,
            value: pushed?,
         })
      },
      _ => {
         global.map(|target| {
            Op::Global {
               target,
               store: false,
            }
         })
      },
   }
}

fn moved(insn: &Instruction, global: Option<usize>) -> Option<Op> {
   use OpKind::{
      Memory,
      Register as Gpr,
   };
   let source = insn.op1_kind();
   let store = insn.op0_kind() == Memory;
   if let Some(target) = global {
      return Some(Op::Global { target, store });
   }
   if store {
      let value = if source == Gpr {
         Value::Reg(gpr(insn.op1_register())?)
      } else {
         Value::Imm(number(insn)?)
      };
      let Place { base, offset, size } = place(insn)?;
      return Some(Op::Store {
         value,
         base,
         offset,
         size,
      });
   }
   let reg = gpr(insn.op0_register())?;
   match source {
      Gpr => {
         Some(Op::Move {
            dst: reg,
            src: gpr(insn.op1_register())?,
         })
      },
      Memory => {
         let Place { base, offset, size } = place(insn)?;
         let Some(index) = gpr(insn.memory_index()) else {
            return Some(Op::Load {
               reg,
               base,
               offset,
               size,
            });
         };
         let scale = insn.memory_index_scale().to_le_bytes()[0];
         Some(Op::LoadIndexed {
            reg,
            base,
            index,
            scale,
            offset,
            size,
         })
      },
      _ => {
         Some(Op::Imm {
            reg,
            value: number(insn)?,
         })
      },
   }
}

const PUSH_FP: [u8; 1] = [0x55];
const FRAME: Op = Op::Move { dst: FP, src: SP };

#[derive(Default)]
struct Stack {
   pushed: Option<u64>,
   probed: Option<isize>,
   frame:  Option<Frame>,
}

impl Stack {
   fn moved_by(&self, insn: &Instruction) -> Option<isize> {
      let number = || {
         let number = insn.try_immediate(1).ok()?;
         (sets(insn) == Register::RSP).then(|| signed(number))
      };
      let probed = || {
         let probed = (sets(insn), insn.op1_register()) == (Register::RSP, Register::RAX);
         self.probed.filter(|_| probed)
      };
      match insn.mnemonic() {
         Mnemonic::Push => Some(-WORD),
         Mnemonic::Pop => Some(WORD),
         Mnemonic::Add => number(),
         Mnemonic::Sub => number().or_else(probed).map(|by| -by),
         _ => None,
      }
   }

   fn pass(&mut self, insn: &Instruction, op: Op, moved: Option<isize>) {
      if matches!(sets(insn), Register::EAX | Register::RAX) {
         self.probed = match op {
            Op::Imm { value, .. } if insn.mnemonic() == Mnemonic::Mov => Some(signed(value)),
            _ => None,
         };
      }
      let pushes = matches!(
         (insn.mnemonic(), insn.op0_kind()),
         (
            Mnemonic::Push,
            OpKind::Immediate8to64 | OpKind::Immediate32to64
         )
      );
      self.pushed = pushes.then(|| insn.immediate(0));
      self.frame = self.frame.and_then(|frame| frame.after(insn, op, moved));
   }
}

#[derive(Clone, Copy, Default)]
struct Frame {
   depth: isize,
   body:  Option<isize>,
}

impl Frame {
   fn after(self, insn: &Instruction, op: Op, moved: Option<isize>) -> Option<Self> {
      let depth = match (moved, op) {
         (Some(by), _) => self.depth - by,
         (_, Op::Move { dst: SP, src: FP }) => 0,
         (
            _,
            Op::Offset {
               reg: SP,
               base: FP,
               offset,
            },
         ) => -offset,
         _ if sets(insn) == Register::RSP => return None,
         _ => self.depth,
      };
      let body = match insn.mnemonic() {
         Mnemonic::Push => self.body,
         Mnemonic::Sub if moved.is_some() => Some(depth),
         _ => self.body.or(Some(self.depth)),
      };
      let ends = matches!(op, Op::Ret | Op::Jump(_));
      Some(Self {
         depth: body.filter(|_| ends).unwrap_or(depth),
         body,
      })
   }
}
