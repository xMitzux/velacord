use phoenix_hook::image::Format;

use crate::{
   Found,
   index::Index,
};

pub const LINUX_ONLY: &str = "Linux only";

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Decorations {
   pub wayland: usize,
   pub x11:     usize,
}

pub fn decorations(ix: &Index<'_>) -> Found<Decorations> {
   if ix.image.format != Format::Elf {
      return Err(LINUX_ONLY.to_owned());
   }
   let warns = |line: &str| ix.literal(line.as_bytes()).one(line).map(|func| func.start);
   let wayland = warns("Server-side decorations requested, but the Wayland server")?;
   let x11 = warns("X11 ChangeProperty for _MOTIF_WM_HINTS failed")?;
   Ok(Decorations { wayland, x11 })
}
