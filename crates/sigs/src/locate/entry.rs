use phoenix_hook::image::Image;

use crate::{
   Found,
   index::{
      Func,
      Index,
      Isa,
      op,
   },
};

#[cfg(desktop_locators)]
pub fn hookable(ix: &Index<'_>, func: usize) -> Found<String> {
   if matches!(ix.isa, Isa::X86_64 { .. }) {
      let moved = entry_moved(ix.image, func)?;
      return Ok(format!("{func:#x} ({moved} bytes moved)"));
   }
   entry_hookable(ix, func)?;
   Ok(format!("{func:#x}"))
}

#[cfg(desktop_locators)]
pub fn entry_moved(image: &Image<'_>, func: usize) -> Found<usize> {
   match phoenix_hook::x86::displaced(image, func) {
      Ok(moved) => Ok(moved.iter().map(iced_x86::Instruction::len).sum()),
      Err(err) => Err(format!("{func:#x}: {err}")),
   }
}

pub fn entry_hookable(ix: &Index<'_>, func: usize) -> Found<()> {
   if ix.isa == Isa::Aarch64 {
      opening_hookable(ix.image, func, ix.func(func)?.end)
   } else {
      Ok(())
   }
}

pub fn opening_hookable(image: &Image<'_>, func: usize, end: usize) -> Found<()> {
   const JUMP: usize = 20;
   const MOVED: usize = 4;
   const X16_X17: u32 = 0b11 << 16;
   let size = end.saturating_sub(func);
   if size < JUMP {
      return Err(format!(
         "{func:#x} has only {size} of the {JUMP} bytes a hook needs"
      ));
   }
   let opening = op::decode_head(image, Isa::Aarch64, func, end, MOVED);
   let written = opening
      .iter()
      .fold(0, |written, step| written | step.writes);
   if written & X16_X17 == X16_X17 {
      return Err(format!(
         "{func:#x} opens with x16 and x17, a hook can't jump back"
      ));
   }
   Ok(())
}

#[must_use]
pub fn stack_arg(ix: &Index<'_>, at: isize) -> Option<usize> {
   const MOST: usize = 32;
   let first = ix.isa.arg_regs();
   let index = ix.isa.spilled_at(at - ix.isa.pushed_by_call())?;
   (index < first + MOST).then_some(index)
}

#[must_use]
pub fn stack_arity(ix: &Index<'_>, func: &Func<'_>) -> Option<usize> {
   let body = func.flat_body();
   let read = body.lines().filter_map(|line| {
      let (_, from) = line.op().load()?;
      stack_arg(ix, line.on_stack(from)?)
   });
   read.max().map(|last| last + 1)
}
