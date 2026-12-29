use std::{
   ptr,
   sync::OnceLock,
};

#[cfg(arm64_desktop)] use phoenix_hook::arm64 as hooks;
#[cfg(x86_desktop)] use phoenix_hook::x86 as hooks;
use phoenix_hook::{
   HookWatch,
   image::Image,
};
use phoenix_sigs::locate::rows::MemberView;

use crate::redraw::{
   self,
   Target,
};

const VIEWS: usize = 2;

static WATCHED: [OnceLock<HookWatch>; VIEWS] = [const { OnceLock::new() }; VIEWS];

pub fn is_watched() -> bool {
   WATCHED.iter().any(|view| view.get().is_some())
}

pub fn install(image: &Image<'static>, views: &[MemberView]) {
   if !redraw::available() {
      return;
   }
   for (view, watched) in views.iter().zip(&WATCHED) {
      match unsafe { hooks::observe(image, view.func, on_view, view.window) } {
         Ok(hook) => {
            watched.get_or_init(|| hook);
            redraw::watch(Target::Members);
         },
         Err(err) => log::warn!("desktop members: member view capture failed: {err}"),
      }
   }
}

extern "C" fn on_view(window: usize, registers: &hooks::HeldRegs) {
   if let Some(window) = argument(registers, window) {
      unsafe { redraw::capture(Target::Members, ptr::with_exposed_provenance_mut(window)) };
   }
}

#[cfg(arm64_desktop)]
fn argument(registers: &hooks::HeldRegs, index: usize) -> Option<usize> {
   usize::try_from(*registers.x.get(index)?).ok()
}

#[cfg(x86_desktop)]
fn argument(registers: &hooks::HeldRegs, index: usize) -> Option<usize> {
   use std::mem::offset_of;

   use crate::host::{
      WORD,
      peek,
   };

   #[cfg(windows)]
   const BEHIND_RETURN: usize = 5;
   #[cfg(unix)]
   const BEHIND_RETURN: usize = 1;

   #[cfg(windows)]
   let passed = registers.args();
   #[cfg(unix)]
   let passed = {
      let [first, second, third, fourth] = registers.args();
      [first, second, third, fourth, registers.r8, registers.r9]
   };
   if let Some(&word) = passed.get(index) {
      return usize::try_from(word).ok();
   }
   let returned = ptr::from_ref(registers).expose_provenance() + offset_of!(hooks::HeldRegs, ret);
   let [word] = peek(returned + (BEHIND_RETURN + index - passed.len()) * WORD)?;
   Some(word)
}

#[cfg(all(test, x86_desktop))]
mod tests {
   use super::*;

   #[repr(C)]
   struct Called {
      registers: hooks::HeldRegs,
      stack:     [usize; 8],
   }

   #[test]
   fn arguments_come_from_the_registers_and_then_from_the_stack() {
      #[cfg(windows)]
      let (registers, on_stack) = (
         hooks::HeldRegs {
            rcx: 1,
            rdx: 2,
            r8:  3,
            r9:  4,
            ret: 99,
         },
         4,
      );
      #[cfg(unix)]
      let (registers, on_stack) = (
         hooks::HeldRegs {
            rdi: 1,
            rsi: 2,
            rdx: 3,
            rcx: 4,
            r8:  5,
            r9:  6,
            rax: 98,
            ret: 99,
         },
         0,
      );
      let mut called = Called {
         registers,
         stack: [0; 8],
      };
      called.stack[on_stack] = 70;
      called.stack[on_stack + 1] = 71;
      let from_registers = on_stack.max(6) - 2 * usize::from(cfg!(windows));
      for index in 0..from_registers {
         assert_eq!(argument(&called.registers, index), Some(index + 1));
      }
      assert_eq!(argument(&called.registers, from_registers), Some(70));
      assert_eq!(argument(&called.registers, from_registers + 1), Some(71));
   }
}
