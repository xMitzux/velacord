use phoenix_hook::{
   image::Image,
   opening,
};

use crate::{
   Found,
   index::{
      CodeMap,
      Func,
      Isa,
   },
};

pub fn hookable(ix: &CodeMap<'_>, func: usize) -> Found<String> {
   if matches!(ix.isa, Isa::X86_64 { .. }) {
      let moved = entry_bytes_to_move(ix.image, func)?;
      return Ok(format!("{func:#x}, moved by {moved} bytes"));
   }
   check_entry_for_hook(ix, func)?;
   Ok(format!("{func:#x}"))
}

pub fn entry_bytes_to_move(image: &Image<'_>, func: usize) -> Found<usize> {
   opening::x86::takes_hook(image, func)
}

pub fn check_entry_for_hook(ix: &CodeMap<'_>, func: usize) -> Found<()> {
   if ix.isa == Isa::Aarch64 {
      check_opening_for_hook(ix.image, func, ix.func(func)?.end)
   } else {
      Ok(())
   }
}

pub fn check_opening_for_hook(image: &Image<'_>, func: usize, end: usize) -> Found<()> {
   opening::arm64::takes_hook(image, func, end)
}

#[must_use]
pub fn argument_on_stack(ix: &CodeMap<'_>, at: isize) -> Option<usize> {
   const MOST: usize = 32;
   let first = ix.isa.arg_regs();
   let index = ix.isa.spilled_at(at - ix.isa.pushed_by_call())?;
   (index < first + MOST).then_some(index)
}

#[must_use]
pub fn arguments_on_stack(ix: &CodeMap<'_>, func: &Func<'_>) -> Option<usize> {
   let body = func.flat_body();
   let read = body.lines().filter_map(|line| {
      let (_, from) = line.op().load()?;
      argument_on_stack(ix, line.on_stack(from)?)
   });
   read.max().map(|last| last + 1)
}
