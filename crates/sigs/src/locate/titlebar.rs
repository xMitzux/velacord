use phoenix_hook::image::Format;

use crate::{
   Found,
   index::CodeMap,
};

pub const ONLY_LINUX: &str = "Linux only";

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Decorations {
   pub wayland: usize,
   pub x11:     usize,
}

pub fn decorations(ix: &CodeMap<'_>) -> Found<Decorations> {
   if ix.image.format != Format::Elf {
      return Err(ONLY_LINUX.to_owned());
   }
   let warns = |line: &str| ix.literal(line.as_bytes()).one(line).map(|func| func.start);
   let wayland = warns("Server-side decorations requested, but the Wayland server")?;
   let x11 = warns("X11 ChangeProperty for _MOTIF_WM_HINTS failed")?;
   Ok(Decorations { wayland, x11 })
}
