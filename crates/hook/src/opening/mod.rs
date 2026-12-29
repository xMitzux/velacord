pub mod arm64;
pub mod x86;

#[cfg(arm64_desktop)] mod place_arm64;
#[cfg(x86_desktop)] mod place_x86;

#[cfg(arm64_desktop)]
pub(crate) use self::{
   arm64::JUMP,
   place_arm64::{
      halfway,
      moved,
   },
};
#[cfg(x86_desktop)]
pub(crate) use self::{
   place_x86::{
      halfway,
      moved,
   },
   x86::JUMP,
};

#[cfg(inline_hooks)]
pub(crate) struct Moved {
   pub original: usize,
   pub jump:     [u8; JUMP],
   pub steps:    Vec<(usize, usize)>,
}
