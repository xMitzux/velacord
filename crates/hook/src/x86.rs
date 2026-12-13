#[cfg(any(x86_desktop, windows))] use std::ffi::c_void;
use std::ops::Range;
#[cfg(x86_desktop)] use std::sync::atomic::AtomicPtr;

pub use iced_x86::Register;
use iced_x86::{
   Decoder,
   DecoderOptions,
   FlowControl,
   Formatter as _,
   Instruction,
   IntelFormatter,
};

use crate::image::Image;
#[cfg(windows)] use crate::image::win32;
#[cfg(x86_desktop)]
use crate::{
   Error,
   image::{
      absolute_jump,
      alloc_exec,
   },
};

pub struct Line {
   pub addr:   usize,
   pub len:    usize,
   pub text:   String,
   pub target: Option<usize>,
}

#[expect(clippy::cast_possible_truncation, reason = "x86_64 hosts only")]
const fn addr(value: u64) -> usize {
   value as usize
}

pub const ENTRY_JUMP_LEN: usize = 14;

pub fn displaced(image: &Image<'_>, func: usize) -> Result<Vec<Instruction>, String> {
   let end = match image.function_bounds(func) {
      Some((start, _)) if start != func => {
         return Err(format!("{func:#x} is inside the function at {start:#x}"));
      },
      Some((_, end)) => end,
      None => leaf_end(image, func).ok_or("no unwind data bounds the function")?,
   };
   let code = image
      .read(func, end - func)
      .ok_or("the function is unmapped")?;
   let mut decoder = Decoder::with_ip(64, code, func as u64, DecoderOptions::NONE);
   let mut displaced = Vec::new();
   let mut covered = 0;
   while covered < ENTRY_JUMP_LEN {
      if !decoder.can_decode() {
         return Err("the function is shorter than the 14-byte jump".to_owned());
      }
      let instruction = decoder.decode();
      if instruction.is_invalid() {
         return Err("the opening does not decode".to_owned());
      }
      covered += instruction.len();
      let ends = matches!(
         instruction.flow_control(),
         FlowControl::Return
            | FlowControl::UnconditionalBranch
            | FlowControl::IndirectBranch
            | FlowControl::Interrupt
      );
      if ends && covered < ENTRY_JUMP_LEN {
         return Err("the function ends within the 14-byte jump".to_owned());
      }
      displaced.push(instruction);
   }

   let opening = func + 1..func + covered;
   let mut decoder = Decoder::with_ip(64, code, func as u64, DecoderOptions::NONE);
   let mut instruction = Instruction::default();
   while decoder.can_decode() {
      decoder.decode_out(&mut instruction);
      let branches = matches!(
         instruction.flow_control(),
         FlowControl::ConditionalBranch | FlowControl::UnconditionalBranch | FlowControl::Call
      );
      if branches && opening.contains(&addr(instruction.near_branch_target())) {
         return Err(format!("{:#x} branches into the opening", instruction.ip()));
      }
   }
   Ok(displaced)
}

fn leaf_end(image: &Image<'_>, func: usize) -> Option<usize> {
   const MOST: usize = 0x1000;
   let code = image.read(func, MOST)?;
   let mut decoder = Decoder::with_ip(64, code, func as u64, DecoderOptions::NONE);
   let mut instruction = Instruction::default();
   let mut reach = func;
   while decoder.can_decode() {
      decoder.decode_out(&mut instruction);
      if instruction.is_invalid() {
         return None;
      }
      let next = addr(instruction.next_ip());
      let target = addr(instruction.near_branch_target());
      if (next..func + MOST).contains(&target) {
         reach = reach.max(target);
      }
      let ends = matches!(
         instruction.flow_control(),
         FlowControl::Return | FlowControl::UnconditionalBranch | FlowControl::IndirectBranch
      );
      if ends && next > reach {
         return Some(next);
      }
   }
   None
}

#[must_use]
pub fn disasm(code: &[u8], ip: usize, count: usize) -> Vec<Line> {
   let mut decoder = Decoder::with_ip(64, code, ip as u64, DecoderOptions::NONE);
   let mut formatter = IntelFormatter::new();
   let mut instruction = Instruction::default();
   let mut lines = Vec::new();
   let mut offset = 0;
   while lines.len() < count && decoder.can_decode() {
      decoder.decode_out(&mut instruction);
      if instruction.is_invalid() {
         break;
      }
      let mut text = String::new();
      formatter.format(&instruction, &mut text);
      let target = if instruction.is_ip_rel_memory_operand() {
         Some(instruction.ip_rel_memory_address())
      } else if instruction.near_branch_target() != 0 {
         Some(instruction.near_branch_target())
      } else {
         None
      };
      lines.push(Line {
         addr: ip + offset,
         len: instruction.len(),
         text,
         target: target.and_then(|target| usize::try_from(target).ok()),
      });
      offset += instruction.len();
   }
   lines
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Abi {
   Win64,
   SysV,
}

impl Abi {
   #[must_use]
   pub const fn of(image: &Image<'_>) -> Self {
      if image.pdata.is_some() {
         Self::Win64
      } else {
         Self::SysV
      }
   }

   #[must_use]
   pub const fn arg_regs(self) -> &'static [Register] {
      match self {
         Self::Win64 => &[Register::RCX, Register::RDX, Register::R8, Register::R9],
         Self::SysV => {
            &[
               Register::RDI,
               Register::RSI,
               Register::RDX,
               Register::RCX,
               Register::R8,
               Register::R9,
            ]
         },
      }
   }

   #[must_use]
   pub const fn arg(self, index: usize) -> Register {
      assert!(
         index < 4,
         "Win64 passes four integer arguments in registers"
      );
      self.arg_regs()[index]
   }

   #[must_use]
   pub const fn volatile(self) -> &'static [Register] {
      match self {
         Self::Win64 => {
            &[
               Register::RAX,
               Register::RCX,
               Register::RDX,
               Register::R8,
               Register::R9,
               Register::R10,
               Register::R11,
            ]
         },
         Self::SysV => {
            &[
               Register::RAX,
               Register::RCX,
               Register::RDX,
               Register::RSI,
               Register::RDI,
               Register::R8,
               Register::R9,
               Register::R10,
               Register::R11,
            ]
         },
      }
   }
}

#[derive(Default)]
struct Constants {
   pushed: Option<u64>,
}

impl Constants {
   fn loaded(&mut self, instruction: &Instruction) -> Option<u64> {
      use iced_x86::{
         Mnemonic,
         OpKind,
      };
      let immediate = |operand: u32| {
         matches!(
            instruction.op_kind(operand),
            OpKind::Immediate8
               | OpKind::Immediate8to32
               | OpKind::Immediate8to64
               | OpKind::Immediate32
               | OpKind::Immediate32to64
               | OpKind::Immediate64
         )
         .then(|| instruction.immediate(operand))
      };
      match instruction.mnemonic() {
         Mnemonic::Push => {
            self.pushed = immediate(0);
            None
         },
         Mnemonic::Pop => self.pushed.take(),
         Mnemonic::Mov => {
            self.pushed = None;
            immediate(1)
         },
         _ => {
            self.pushed = None;
            None
         },
      }
   }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct ArgUse {
   pub extent:     usize,
   pub calls:      Vec<[Option<usize>; 4]>,
   pub copies:     Vec<StructCopy>,
   pub dispatches: Vec<usize>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct StructCopy {
   pub offset:      usize,
   pub len:         usize,
   pub after_calls: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Holds {
   Pointer(usize),
   Value(usize),
   Slot(usize),
}

struct ArgTracker {
   held:     Vec<(Register, Holds)>,
   constant: Vec<(Register, u64)>,
   spilled:  Vec<((Register, u64), Holds)>,
   found:    ArgUse,
}

impl ArgTracker {
   const FIELD_LIMIT: u64 = 0x1000;

   fn holds(&self, register: Register) -> Option<Holds> {
      let register = register.full_register();
      self
         .held
         .iter()
         .find(|(held, _)| *held == register)
         .map(|&(_, holds)| holds)
   }

   fn pointer(&self, register: Register) -> Option<usize> {
      match self.holds(register)? {
         Holds::Pointer(offset) => Some(offset),
         _ => None,
      }
   }

   fn value(&self, register: Register) -> Option<usize> {
      match self.holds(register)? {
         Holds::Value(offset) => Some(offset),
         _ => None,
      }
   }

   fn field(&self, base: Register, displacement: u64) -> Option<usize> {
      (displacement < Self::FIELD_LIMIT)
         .then(|| Some(self.pointer(base)? + addr(displacement)))
         .flatten()
   }

   fn memory_field(&self, instruction: &Instruction) -> Option<(u32, usize)> {
      use iced_x86::OpKind;
      let operand =
         (0..instruction.op_count()).find(|&op| instruction.op_kind(op) == OpKind::Memory)?;
      (instruction.memory_index() == Register::None)
         .then(|| {
            self.field(
               instruction.memory_base(),
               instruction.memory_displacement64(),
            )
         })
         .flatten()
         .map(|offset| (operand, offset))
   }

   fn call(&mut self, abi: Abi) {
      let stands_for = |register| {
         match self.holds(register)? {
            Holds::Pointer(offset) | Holds::Slot(offset) => Some(offset),
            Holds::Value(_) => None,
         }
      };
      let args = [0, 1, 2, 3].map(|arg| stands_for(abi.arg(arg)));
      self.found.calls.push(args);
      self
         .held
         .retain(|(register, _)| !abi.volatile().contains(register));
      self
         .constant
         .retain(|(register, _)| !abi.volatile().contains(register));
   }

   fn spill(&mut self, instruction: &Instruction) -> Option<(Register, Holds)> {
      use iced_x86::{
         Code,
         OpKind,
      };
      let base = instruction.memory_base();
      if instruction.memory_index() != Register::None
         || !matches!(base, Register::RSP | Register::RBP)
      {
         return None;
      }
      let slot = (base, instruction.memory_displacement64());
      if instruction.op0_kind() == OpKind::Memory {
         self.spilled.retain(|(held, _)| *held != slot);
         if instruction.code() == Code::Mov_rm64_r64
            && let Some(holds) = self.holds(instruction.op1_register())
         {
            self.spilled.push((slot, holds));
         }
         return None;
      }
      (instruction.code() == Code::Mov_r64_rm64)
         .then(|| self.spilled.iter().find(|(held, _)| *held == slot))
         .flatten()
         .map(|&(_, holds)| (instruction.op0_register().full_register(), holds))
   }

   fn step(&mut self, instruction: &Instruction) -> Option<(Register, Holds)> {
      use iced_x86::{
         Code,
         Mnemonic,
         OpKind,
      };
      let target = (instruction.op0_kind() == OpKind::Register)
         .then(|| instruction.op0_register().full_register());
      let sixteen = matches!(
         instruction.mnemonic(),
         Mnemonic::Movups | Mnemonic::Movaps | Mnemonic::Movdqu | Mnemonic::Movdqa
      );
      match (
         instruction.mnemonic(),
         self.memory_field(instruction),
         target,
      ) {
         (Mnemonic::Lea, Some((1, offset)), Some(target)) => Some((target, Holds::Pointer(offset))),
         (Mnemonic::Mov, Some((1, offset)), Some(target))
            if instruction.code() == Code::Mov_r64_rm64 =>
         {
            Some((target, Holds::Value(offset)))
         },
         (Mnemonic::Mov, None, Some(target))
            if matches!(instruction.code(), Code::Mov_r64_rm64 | Code::Mov_rm64_r64)
               && instruction.op1_kind() == OpKind::Register =>
         {
            Some((target, self.holds(instruction.op1_register())?))
         },
         (_, Some((1, offset)), Some(target)) if sixteen => Some((target, Holds::Value(offset))),
         (..)
            if sixteen
               && instruction.op0_kind() == OpKind::Memory
               && instruction.memory_displacement64() == 0
               && instruction.memory_index() == Register::None =>
         {
            let offset = self.value(instruction.op1_register())?;
            Some((
               instruction.memory_base().full_register(),
               Holds::Slot(offset),
            ))
         },
         (Mnemonic::Movsxd, ..) => {
            let offset = self.value(instruction.memory_index())?;
            self.found.dispatches.push(offset);
            None
         },
         (Mnemonic::Movsb, ..) if instruction.has_rep_prefix() => {
            let offset = self.pointer(Register::RSI)?;
            let &(_, len) = self
               .constant
               .iter()
               .find(|(register, _)| *register == Register::RCX)?;
            self.found.copies.push(StructCopy {
               offset,
               len: addr(len),
               after_calls: self.found.calls.len(),
            });
            None
         },
         _ => None,
      }
   }
}

#[must_use]
pub fn arg_use(abi: Abi, index: usize, code: &[u8], ip: usize) -> ArgUse {
   use iced_x86::{
      InstructionInfoFactory,
      Mnemonic,
      OpAccess,
      OpKind,
   };

   let mut decoder = Decoder::with_ip(64, code, ip as u64, DecoderOptions::NONE);
   let mut factory = InstructionInfoFactory::new();
   let mut constants = Constants::default();
   let mut tracker = ArgTracker {
      held:     vec![(abi.arg(index), Holds::Pointer(0))],
      constant: Vec::new(),
      spilled:  Vec::new(),
      found:    ArgUse::default(),
   };
   while decoder.can_decode() {
      let instruction = decoder.decode();
      if instruction.is_invalid() {
         break;
      }
      if instruction.mnemonic() == Mnemonic::Call {
         tracker.call(abi);
         continue;
      }
      let info = factory.info(&instruction);
      for memory in info.used_memory() {
         if memory.index() == Register::None
            && let Some(offset) = tracker.field(memory.base(), memory.displacement())
         {
            tracker.found.extent = tracker
               .found
               .extent
               .max(offset + memory.memory_size().size());
         }
      }
      let new = tracker
         .spill(&instruction)
         .or_else(|| tracker.step(&instruction));
      let loaded = constants.loaded(&instruction);
      let written = info
         .used_registers()
         .iter()
         .filter(|used| {
            matches!(
               used.access(),
               OpAccess::Write
                  | OpAccess::CondWrite
                  | OpAccess::ReadWrite
                  | OpAccess::ReadCondWrite
            )
         })
         .map(|used| used.register().full_register())
         .collect::<Vec<_>>();
      tracker
         .held
         .retain(|(register, _)| !written.contains(register));
      tracker
         .constant
         .retain(|(register, _)| !written.contains(register));
      tracker
         .spilled
         .retain(|((base, _), _)| !written.contains(base));
      if let Some(new) = new {
         tracker.held.retain(|(register, _)| *register != new.0);
         tracker.held.push(new);
      }
      if let Some(value) = loaded
         && instruction.op0_kind() == OpKind::Register
      {
         tracker
            .constant
            .push((instruction.op0_register().full_register(), value));
      }
   }
   tracker.found
}

#[must_use]
pub fn sret_stores(abi: Abi, code: &[u8], ip: usize) -> Vec<(usize, usize)> {
   use iced_x86::{
      Code,
      InstructionInfoFactory,
      Mnemonic,
      OpAccess,
      OpKind,
   };

   let writes = |access: OpAccess| {
      matches!(
         access,
         OpAccess::Write | OpAccess::CondWrite | OpAccess::ReadWrite | OpAccess::ReadCondWrite
      )
   };
   let (dest, len) = (abi.arg(0), abi.arg(2));

   let mut decoder = Decoder::with_ip(64, code, ip as u64, DecoderOptions::NONE);
   let mut factory = InstructionInfoFactory::new();
   let mut constants = Constants::default();
   let mut holders = vec![dest];
   let mut len_imm = None;
   let mut stores = Vec::new();
   while decoder.can_decode() {
      let instruction = decoder.decode();
      if instruction.is_invalid() || instruction.mnemonic() == Mnemonic::Ret {
         break;
      }
      if instruction.mnemonic() == Mnemonic::Call {
         if holders.contains(&dest)
            && let Some(len) = len_imm
         {
            stores.push((0, len));
         }
         holders.retain(|register| !abi.volatile().contains(register));
         len_imm = None;
         continue;
      }
      let constant = constants.loaded(&instruction);
      let info = factory.info(&instruction);
      for memory in info.used_memory() {
         if writes(memory.access())
            && holders.contains(&memory.base())
            && memory.index() == Register::None
         {
            stores.push((addr(memory.displacement()), memory.memory_size().size()));
         }
      }
      let copied = matches!(instruction.code(), Code::Mov_r64_rm64 | Code::Mov_rm64_r64)
         && instruction.op0_kind() == OpKind::Register
         && instruction.op1_kind() == OpKind::Register
         && holders.contains(&instruction.op1_register());
      let written = info
         .used_registers()
         .iter()
         .filter(|used| writes(used.access()))
         .map(|used| used.register().full_register())
         .collect::<Vec<_>>();
      for register in written {
         holders.retain(|&held| held != register);
         if copied && register == instruction.op0_register() {
            holders.push(register);
         }
         if register == len {
            len_imm = constant.and_then(|value| usize::try_from(value).ok());
         }
      }
   }
   stores
}

#[must_use]
pub fn call_target(image: &Image<'_>, code: &[u8], ip: usize) -> Option<(usize, usize)> {
   let rel = |at: usize| {
      let bytes = code.get(at..at + 4)?;
      Some(i32::from_le_bytes(bytes.try_into().ok()?) as isize)
   };
   match code {
      [0xE8, ..] => Some((5, (ip + 5).checked_add_signed(rel(1)?)?)),
      [0xFF, 0x15, ..] => {
         let slot = (ip + 6).checked_add_signed(rel(2)?)?;
         let callee = image
            .read_usize(slot)
            .filter(|&callee| image.is_code(callee))?;
         Some((6, callee))
      },
      _ => None,
   }
}

#[must_use]
pub fn jump_target(image: &Image<'_>, code: &[u8], ip: usize) -> Option<usize> {
   let rel = |at: usize| {
      let bytes = code.get(at..at + 4)?;
      Some(i32::from_le_bytes(bytes.try_into().ok()?) as isize)
   };
   match code {
      [0xE9, ..] => (ip + 5).checked_add_signed(rel(1)?),
      [0xFF, 0x25, ..] => image.read_usize((ip + 6).checked_add_signed(rel(2)?)?),
      _ => None,
   }
}

pub struct CodeRef {
   pub function: usize,
   pub line:     Line,
}

#[must_use]
pub fn code_refs(image: &Image<'_>, targets: Range<usize>) -> Vec<CodeRef> {
   image
      .rip_refs(targets)
      .into_iter()
      .filter_map(|(field, target)| {
         let (start, end) = image.function_bounds(field)?;
         let line = disasm(image.read(start, end - start)?, start, usize::MAX)
            .into_iter()
            .find(|line| (line.addr..line.addr + line.len).contains(&field))?;
         (line.target == Some(target)).then_some(CodeRef {
            function: start,
            line,
         })
      })
      .collect()
}

const LITERAL_REACH: usize = 512;

#[must_use]
pub fn literal_loads(image: &Image<'_>, at: usize) -> Vec<CodeRef> {
   let mut loads = code_refs(image, at.saturating_sub(LITERAL_REACH)..at + 1);
   let start = loads.iter().filter_map(|load| load.line.target).max();
   loads.retain(|load| load.line.target == start);
   loads
}

#[cfg(windows)]
#[must_use]
pub fn read_memory(addr: usize, len: usize) -> Option<Vec<u8>> {
   let mut buffer = vec![0u8; len];
   let mut read = 0usize;
   let ok = unsafe {
      win32::ReadProcessMemory(
         win32::GetCurrentProcess(),
         addr as *const c_void,
         buffer.as_mut_ptr().cast(),
         len,
         &raw mut read,
      )
   };
   (ok != 0 || read > 0).then(|| {
      buffer.truncate(read);
      buffer
   })
}

#[cfg(target_os = "linux")]
#[must_use]
pub fn read_memory(addr: usize, len: usize) -> Option<Vec<u8>> {
   let mut buffer = vec![0u8; len];
   let local = libc::iovec {
      iov_base: buffer.as_mut_ptr().cast(),
      iov_len:  len,
   };
   let remote = libc::iovec {
      iov_base: addr as *mut std::ffi::c_void,
      iov_len:  len,
   };
   let read = unsafe {
      libc::process_vm_readv(libc::getpid(), &raw const local, 1, &raw const remote, 1, 0)
   };
   let read = usize::try_from(read).ok().filter(|&read| read > 0)?;
   buffer.truncate(read);
   Some(buffer)
}

#[cfg(target_os = "macos")]
#[must_use]
pub fn read_memory(addr: usize, len: usize) -> Option<Vec<u8>> {
   unsafe extern "C" {
      static mach_task_self_: u32;
      fn mach_vm_read_overwrite(
         task: u32,
         address: u64,
         size: u64,
         data: u64,
         out_size: *mut u64,
      ) -> i32;
   }

   let mut buffer = vec![0u8; len];
   let mut read = 0u64;
   let status = unsafe {
      mach_vm_read_overwrite(
         mach_task_self_,
         addr as u64,
         len as u64,
         buffer.as_mut_ptr() as u64,
         &raw mut read,
      )
   };
   let read = usize::try_from(read)
      .ok()
      .filter(|&read| status == 0 && read > 0)?;
   buffer.truncate(read);
   Some(buffer)
}

#[cfg(all(windows, target_arch = "x86_64"))]
#[repr(C)]
pub struct Regs {
   pub r9:  u64,
   pub r8:  u64,
   pub rdx: u64,
   pub rcx: u64,
   pub ret: u64,
}

#[cfg(all(windows, target_arch = "x86_64"))]
impl Regs {
   #[must_use]
   pub const fn args(&self) -> [u64; 4] {
      [self.rcx, self.rdx, self.r8, self.r9]
   }
}

#[cfg(all(target_arch = "x86_64", any(target_os = "linux", target_os = "macos")))]
#[repr(C)]
pub struct Regs {
   pub r9:  u64,
   pub r8:  u64,
   pub rcx: u64,
   pub rdx: u64,
   pub rsi: u64,
   pub rdi: u64,
   pub rax: u64,
   pub ret: u64,
}

#[cfg(all(target_arch = "x86_64", any(target_os = "linux", target_os = "macos")))]
impl Regs {
   #[must_use]
   pub const fn args(&self) -> [u64; 4] {
      [self.rdi, self.rsi, self.rdx, self.rcx]
   }
}

#[cfg(x86_desktop)]
pub type Observer = extern "C" fn(ctx: usize, regs: &Regs);

#[cfg(x86_desktop)]
pub unsafe fn observe(
   image: &Image<'static>,
   addr: usize,
   observer: Observer,
   ctx: usize,
) -> Result<crate::Observed, Error> {
   const JMP_RIP: usize = 6;

   let mut code = stub(observer, ctx);
   while !(code.len() + JMP_RIP).is_multiple_of(8) {
      code.push(0x90);
   }
   code.extend(absolute_jump(0));
   let page = alloc_exec(0, code.len()).ok_or_else(|| {
      Error::Attach {
         backend: "observe",
         target:  addr,
         message: "no memory for the stub".to_owned(),
      }
   })?;
   unsafe { std::ptr::copy_nonoverlapping(code.as_ptr(), page as *mut u8, code.len()) };
   let slot = unsafe { &*((page + code.len() - 8) as *const AtomicPtr<c_void>) };
   let (target, stub) = image.hook_targets(addr, page)?;
   let hook = unsafe { crate::Inline::attach_into(target, stub, slot) }?;
   Ok(crate::Observed { addr, hook })
}

#[cfg(all(target_arch = "x86_64", any(target_os = "linux", target_os = "macos")))]
fn stub(observer: Observer, ctx: usize) -> Vec<u8> {
   let mut code = vec![
      0x50, 0x57, 0x56, 0x52, 0x51, 0x41, 0x50, 0x41, 0x51, 0x48, 0x81, 0xEC, 0x80, 0x00, 0x00, 0x00,
   ];
   for xmm in 0..8u8 {
      code.extend([0xF3, 0x0F, 0x7F, 0x44 | xmm << 3, 0x24, xmm * 16]);
   }
   code.extend([0x48, 0x8D, 0xB4, 0x24, 0x80, 0x00, 0x00, 0x00]);
   code.extend([0x48, 0xBF]);
   code.extend(ctx.to_le_bytes());
   code.extend([0x48, 0xB8]);
   code.extend((observer as usize).to_le_bytes());
   code.extend([0xFF, 0xD0]);
   for xmm in 0..8u8 {
      code.extend([0xF3, 0x0F, 0x6F, 0x44 | xmm << 3, 0x24, xmm * 16]);
   }
   code.extend([
      0x48, 0x81, 0xC4, 0x80, 0x00, 0x00, 0x00, 0x41, 0x59, 0x41, 0x58, 0x59, 0x5A, 0x5E, 0x5F, 0x58,
   ]);
   code
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn stub(observer: Observer, ctx: usize) -> Vec<u8> {
   let mut code = vec![
      0x51, 0x52, 0x41, 0x50, 0x41, 0x51,
      0x48, 0x83, 0xEC, 0x68,
      0xF3, 0x0F, 0x7F, 0x44, 0x24, 0x20,
      0xF3, 0x0F, 0x7F, 0x4C, 0x24, 0x30,
      0xF3, 0x0F, 0x7F, 0x54, 0x24, 0x40,
      0xF3, 0x0F, 0x7F, 0x5C, 0x24, 0x50,
      0x48, 0x8D, 0x54, 0x24, 0x68,
      0x48, 0xB9,
   ];
   code.extend(ctx.to_le_bytes());
   code.extend([0x48, 0xB8]);
   code.extend((observer as usize).to_le_bytes());
   code.extend([
      0xFF, 0xD0,
      0xF3, 0x0F, 0x6F, 0x44, 0x24, 0x20,
      0xF3, 0x0F, 0x6F, 0x4C, 0x24, 0x30,
      0xF3, 0x0F, 0x6F, 0x54, 0x24, 0x40,
      0xF3, 0x0F, 0x6F, 0x5C, 0x24, 0x50,
      0x48, 0x83, 0xC4, 0x68,
      0x41, 0x59, 0x41, 0x58, 0x5A, 0x59,
   ]);
   code
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn sret_stores_follow_the_return_pointer() {
      let code = [
         0x48, 0x89, 0xC8,
         0x88, 0x90, 0x23, 0x03, 0x00, 0x00,
         0x48, 0x83, 0xA0, 0x80, 0x00, 0x00, 0x00, 0x00,
         0x48, 0x89, 0x51, 0x08,
         0x48, 0x89, 0xC1,
         0x41, 0xB8, 0x40, 0x00, 0x00, 0x00,
         0xE8, 0x00, 0x00, 0x00, 0x00,
         0x48, 0x89, 0x48, 0x10,
         0xC3,
         0x48, 0x89, 0x01,
      ];
      assert_eq!(sret_stores(Abi::Win64, &code, 0x1000), [
         (0x323, 1),
         (0x80, 8),
         (8, 8),
         (0, 0x40)
      ]);
   }

   #[test]
   fn arg_use_reads_send_in_the_linux_build_from_2026_11_23() {
      let code = [
         0x48, 0x89, 0xF3,
         0xE8, 0x00, 0x00, 0x00, 0x00,
         0x48, 0x8B, 0x83, 0x08, 0x01, 0x00, 0x00,
         0x48, 0x8D, 0x94, 0x24, 0x80, 0x09, 0x00, 0x00,
         0x48, 0x89, 0x42, 0x10,
         0x0F, 0x10, 0x83, 0xF8, 0x00, 0x00, 0x00,
         0x0F, 0x29, 0x02,
         0x48, 0x8D, 0x8B, 0xB0, 0x00, 0x00, 0x00,
         0xE8, 0x00, 0x00, 0x00, 0x00,
         0x6A, 0x60,
         0x59,
         0x48, 0x89, 0xD7,
         0x48, 0x89, 0xDE,
         0xF3, 0xA4,
         0x48, 0x8B, 0x43, 0x78,
         0x49, 0x63, 0x04, 0x87,
         0xC3,
         0x40, 0x8A, 0xAB, 0x62, 0x01, 0x00, 0x00,
      ];
      let used = arg_use(Abi::SysV, 1, &code, 0x1000);
      assert_eq!(used.extent, 0x163);
      assert_eq!(used.calls, [[None, Some(0), None, None], [
         None,
         None,
         Some(0xF8),
         Some(0xB0)
      ]]);
      assert_eq!(used.copies, [StructCopy {
         offset:      0,
         len:         0x60,
         after_calls: 2,
      }]);
      assert_eq!(used.dispatches, [0x78]);
   }

   #[test]
   fn arg_use_follows_the_request_through_a_frame_slot() {
      let code = [
         0x48, 0x89, 0x95, 0xB0, 0x0B, 0x00, 0x00,
         0xE8, 0x00, 0x00, 0x00, 0x00,
         0x48, 0x8B, 0x95, 0xB0, 0x0B, 0x00, 0x00,
         0x48, 0x8D, 0x5A, 0x60,
         0x48, 0x8B, 0x03,
         0x48, 0x63, 0x04, 0x81,
         0x48, 0x8B, 0x8D, 0xB0, 0x0B, 0x00, 0x00,
         0x48, 0x8B, 0x81, 0xD0, 0x00, 0x00, 0x00,
         0x4C, 0x8D, 0x85, 0xB0, 0x07, 0x00, 0x00,
         0x49, 0x89, 0x40, 0x10,
         0x0F, 0x10, 0x81, 0xC0, 0x00, 0x00, 0x00,
         0x41, 0x0F, 0x29, 0x00,
         0x48, 0x8B, 0x81, 0xA8, 0x00, 0x00, 0x00,
         0x4C, 0x8D, 0x8D, 0xD0, 0x09, 0x00, 0x00,
         0x49, 0x89, 0x41, 0x10,
         0x0F, 0x10, 0x81, 0x98, 0x00, 0x00, 0x00,
         0x41, 0x0F, 0x29, 0x01,
         0x48, 0x8D, 0x4D, 0xA0,
         0xE8, 0x00, 0x00, 0x00, 0x00,
         0x6A, 0x60,
         0x59,
         0x4C, 0x8D, 0x85, 0xD0, 0x09, 0x00, 0x00,
         0x4C, 0x89, 0xC7,
         0x48, 0x8B, 0xB5, 0xB0, 0x0B, 0x00, 0x00,
         0xF3, 0xA4,
      ];
      let used = arg_use(Abi::Win64, 1, &code, 0x1000);
      assert_eq!(used.calls, [[None, Some(0), None, None], [
         None,
         Some(0),
         Some(0xC0),
         Some(0x98)
      ]]);
      assert_eq!(used.copies, [StructCopy {
         offset:      0,
         len:         0x60,
         after_calls: 2,
      }]);
      assert_eq!(used.dispatches, [0x60]);
   }

   #[cfg(windows)]
   extern "C" fn ignore(_: usize, _: &Regs) {}

   #[cfg(windows)]
   #[test]
   fn stub_decodes_as_written() {
      let stub = stub(ignore, 7);
      let lines = disasm(&stub, 0, 64);
      let text = lines.iter().map(|line| line.text.clone()).collect::<Vec<_>>();
      assert_eq!(text[..6], [
         "push rcx",
         "push rdx",
         "push r8",
         "push r9",
         "sub rsp,68h",
         "movdqu [rsp+20h],xmm0"
      ]);
      assert!(text.contains(&"lea rdx,[rsp+68h]".to_owned()));
      assert!(text.contains(&"mov rcx,7".to_owned()));
      assert!(text.contains(&"call rax".to_owned()));
      assert_eq!(text[text.len() - 5..], [
         "add rsp,68h",
         "pop r9",
         "pop r8",
         "pop rdx",
         "pop rcx"
      ]);
      assert_eq!(stub.len(), lines.iter().map(|line| line.len).sum::<usize>());
   }
}
