use std::{
   ffi::c_void,
   sync::atomic::AtomicPtr,
};

use super::refused;
use crate::{
   Error,
   exec,
   image::Image,
   process,
   x86,
};

const CALL: u8 = 0xE8;
const JUMP: u8 = 0xE9;
const JUMP_LEN: usize = 5;
const NOP: u8 = 0x90;

const RAX: u8 = 0;
const RCX: u8 = 1;
const RDX: u8 = 2;
#[cfg(unix)]
const RSI: u8 = 6;
#[cfg(unix)]
const RDI: u8 = 7;
const R8: u8 = 8;
const R9: u8 = 9;

#[cfg(windows)]
mod convention {
   use super::*;

   pub const SAVED: &[u8] = &[RCX, RDX, R8, R9];
   pub const VECTORS: u8 = 4;
   pub const SHADOW: u8 = 32;
   pub const FIRST: u8 = RCX;
   pub const SECOND: u8 = RDX;

   #[repr(C)]
   pub struct Regs {
      pub r9:  u64,
      pub r8:  u64,
      pub rdx: u64,
      pub rcx: u64,
      pub ret: u64,
   }

   impl Regs {
      #[must_use]
      pub const fn args(&self) -> [u64; 4] {
         [self.rcx, self.rdx, self.r8, self.r9]
      }
   }
}

#[cfg(unix)]
mod convention {
   use super::*;

   pub const SAVED: &[u8] = &[RAX, RDI, RSI, RDX, RCX, R8, R9];
   pub const VECTORS: u8 = 8;
   pub const SHADOW: u8 = 0;
   pub const FIRST: u8 = RDI;
   pub const SECOND: u8 = RSI;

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

   impl Regs {
      #[must_use]
      pub const fn args(&self) -> [u64; 4] {
         [self.rdi, self.rsi, self.rdx, self.rcx]
      }
   }
}

pub use convention::Regs;
use convention::{
   FIRST,
   SAVED,
   SECOND,
   SHADOW,
   VECTORS,
};

pub type Observer = extern "C" fn(ctx: usize, regs: &Regs);

#[must_use]
pub const fn sret_caller(_: usize) -> Option<usize> {
   None
}

#[must_use]
pub const fn sret_callee(_: usize) -> Option<usize> {
   None
}

fn far_jump(target: usize) -> Vec<u8> {
   [&[0xFF, 0x25, 0, 0, 0, 0][..], &target.to_le_bytes()].concat()
}

fn distance(next: usize, to: usize) -> Option<[u8; 4]> {
   let distance = i32::try_from(to.wrapping_sub(next).cast_signed()).ok()?;
   Some(distance.to_le_bytes())
}

struct Stub(Vec<u8>);

impl Stub {
   fn add(&mut self, code: &[u8]) {
      self.0.extend_from_slice(code);
   }

   fn on_register(&mut self, opcode: u8, register: u8) {
      if register >= R8 {
         self.add(&[0x41]);
      }
      self.add(&[opcode | register & 7]);
   }

   fn move_stack(&mut self, direction: u8, bytes: u8) {
      self.add(&[0x48, 0x81, direction, bytes, 0, 0, 0]);
   }

   fn load(&mut self, register: u8, value: usize) {
      self.add(&[0x48, 0xB8 | register]);
      self.add(&value.to_le_bytes());
   }

   fn vectors(&mut self, opcode: u8) {
      for vector in 0..VECTORS {
         self.add(&[0xF3, 0x0F, opcode, 0x44 | vector << 3, 0x24, SHADOW + vector * 16]);
      }
   }
}

fn stub(observer: Observer, ctx: usize) -> Vec<u8> {
   const PUSH: u8 = 0x50;
   const POP: u8 = 0x58;
   const GROW: u8 = 0xEC;
   const SHRINK: u8 = 0xC4;
   const STORE: u8 = 0x7F;
   const LOAD: u8 = 0x6F;
   const SLOT: usize = size_of::<usize>();

   let uneven = SAVED.len().is_multiple_of(2);
   let frame = SHADOW + VECTORS * 16 + if uneven { 8 } else { 0 };
   let mut stub = Stub(Vec::with_capacity(256));
   for register in SAVED {
      stub.on_register(PUSH, *register);
   }
   stub.move_stack(GROW, frame);
   stub.vectors(STORE);
   stub.add(&[0x48, 0x8D, 0x84 | SECOND << 3, 0x24, frame, 0, 0, 0]);
   stub.load(FIRST, ctx);
   stub.load(RAX, observer as usize);
   stub.add(&[0xFF, 0xD0]);
   stub.vectors(LOAD);
   stub.move_stack(SHRINK, frame);
   for register in SAVED.iter().rev() {
      stub.on_register(POP, *register);
   }
   let jump = far_jump(0);
   while !(stub.0.len() + jump.len()).is_multiple_of(SLOT) {
      stub.add(&[NOP]);
   }
   stub.add(&jump);
   stub.0
}

pub fn observing(observer: Observer, ctx: usize) -> Option<(usize, &'static AtomicPtr<c_void>)> {
   let code = stub(observer, ctx);
   let at = exec::store(&code)?;
   let original = at + code.len() - size_of::<usize>();
   Some((at, unsafe { AtomicPtr::from_ptr(original as *mut *mut c_void) }))
}

impl Image<'static> {
   unsafe fn divert(
      &self,
      site: usize,
      len: usize,
      opcode: u8,
      size: usize,
      code: impl FnOnce(usize) -> Option<Vec<u8>>,
   ) -> Result<(), Error> {
      let next = site + JUMP_LEN;
      let lowest = self.segments.iter().map(|segment| segment.addr).min();
      let room = exec::room_near(next, lowest.unwrap_or(next), size);
      let at = room.ok_or_else(|| refused(site, "there is no free memory close enough"))?;
      let too_far = || refused(site, "a jump target is too far away");
      unsafe { process::write_new_code(at, &code(at).ok_or_else(too_far)?) };

      let mut patch = vec![opcode];
      patch.extend(distance(next, at).ok_or_else(too_far)?);
      patch.resize(len, NOP);
      unsafe { self.write_code(site, &patch) }
   }

   pub unsafe fn hook_call(&self, site: usize, prefix: &[u8], detour: usize) -> Result<usize, Error> {
      let mut lens = [6, JUMP_LEN].into_iter();
      let code = lens.find_map(|len| self.read(site, len)).ok_or(Error::Unmapped { addr: site })?;
      let call = x86::call_target(self, code, site);
      let (len, callee) = call.ok_or_else(|| refused(site, "there is no call here"))?;
      let island = [prefix, &far_jump(detour)].concat();
      unsafe { self.divert(site, len, CALL, island.len(), |_| Some(island)) }?;
      Ok(callee)
   }

   pub unsafe fn hook_branch(
      &self,
      site: usize,
      len: usize,
      code: &[u8],
      exits: &[(usize, usize)],
   ) -> Result<(), Error> {
      if len < JUMP_LEN {
         return Err(refused(site, "there are too few bytes for a jump"));
      }
      if exits.iter().any(|(at, _)| at + 4 > code.len()) {
         return Err(refused(site, "an exit lies outside the new code"));
      }
      let island = |start: usize| {
         let mut code = code.to_vec();
         for &(at, to) in exits {
            code[at..at + 4].copy_from_slice(&distance(start + at + 4, to)?);
         }
         Some(code)
      };
      unsafe { self.divert(site, len, JUMP, code.len(), island) }
   }
}

#[cfg(test)]
mod tests {
   use std::{
      hint::black_box,
      ptr,
   };

   use super::*;

   extern "C" fn nothing(_: usize, _: &Regs) {}

   #[test]
   fn the_stub_puts_everything_back() {
      let stub = stub(nothing, 7);
      let lines = x86::disasm(&stub, 0, usize::MAX);
      let texts: Vec<&str> = lines.iter().map(|line| line.text.as_str()).collect();
      let pushed: Vec<&str> = texts.iter().filter_map(|text| text.strip_prefix("push ")).collect();
      let mut popped: Vec<&str> = texts.iter().filter_map(|text| text.strip_prefix("pop ")).collect();
      popped.reverse();
      assert_eq!((pushed.len(), &pushed), (SAVED.len(), &popped));

      let frame = |name: &str| texts.iter().find_map(|text| text.strip_prefix(name)).unwrap();
      let bytes = usize::from_str_radix(frame("sub rsp,").trim_end_matches('h'), 16).unwrap();
      assert_eq!(frame("sub rsp,"), frame("add rsp,"));
      assert_eq!((8 + pushed.len() * 8 + bytes) % 16, 0, "calls want a stack in steps of 16");
      assert!(bytes >= usize::from(SHADOW) + usize::from(VECTORS) * 16);

      let moved = |text: &&str| text.starts_with("movdqu ");
      assert_eq!(texts.iter().copied().filter(|text| moved(&text)).count(), usize::from(VECTORS) * 2);
      assert!(texts.contains(&"call rax"));
      assert!(stub.len().is_multiple_of(8));
   }

   fn page(code: &[u8]) -> Image<'static> {
      let at = process::runnable(None, 0x1000).unwrap();
      unsafe { process::write_new_code(at, code) };
      let bytes = unsafe { std::slice::from_raw_parts(at as *const u8, 0x1000) };
      let mut image = Image::new("", crate::image::Format::Pe);
      let bytes = std::borrow::Cow::Borrowed(bytes);
      image.segments.push(crate::image::Segment { addr: at, bytes, executable: true, writable: true });
      image
   }

   extern "C" fn nine() -> u32 {
      black_box(9)
   }

   #[test]
   fn a_call_goes_through_the_prefix_to_the_detour() {
      const SITE: usize = 4;
      let code = [
         0x48, 0x83, 0xEC, 0x28, 0xE8, 6, 0, 0, 0, 0x48, 0x83, 0xC4, 0x28, 0xC3, 0xCC, 0xB8, 5, 0, 0, 0, 0xC3,
      ];
      let image = page(&code);
      let at = image.segments[0].addr;
      let run: extern "C" fn() -> u32 = unsafe { std::mem::transmute(ptr::with_exposed_provenance::<()>(at)) };
      assert_eq!(run(), 5);
      let callee = unsafe { image.hook_call(at + SITE, &[NOP, NOP], nine as *const () as usize) }.unwrap();
      assert_eq!((callee, run()), (at + 15, 9));
      let not_a_call = unsafe { image.hook_call(at, &[], callee) };
      assert!(matches!(not_a_call, Err(Error::Attach { .. })));
   }

   #[test]
   fn a_branch_runs_the_new_code_and_leaves_through_its_exits() {
      let mut code = vec![0xB8, 1, 0, 0, 0, 0xC3];
      code.resize(16, 0xCC);
      code.extend([0xB8, 2, 0, 0, 0, 0xC3]);
      let image = page(&code);
      let at = image.segments[0].addr;
      let run: extern "C" fn() -> u32 = unsafe { std::mem::transmute(ptr::with_exposed_provenance::<()>(at)) };
      assert_eq!(run(), 1);
      let jump = [NOP, JUMP, 0, 0, 0, 0];
      unsafe { image.hook_branch(at, 6, &jump, &[(2, at + 16)]) }.unwrap();
      assert_eq!((run(), image.read(at + 5, 1).unwrap()[0]), (2, NOP));
      assert!(unsafe { image.hook_branch(at, 4, &jump, &[]) }.is_err());
      assert!(unsafe { image.hook_branch(at, 5, &jump, &[(3, at)]) }.is_err());
   }
}
