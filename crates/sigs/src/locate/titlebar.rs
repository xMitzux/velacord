use crate::{
   Found,
   index::Index,
};

pub const LINUX_ONLY: &str = "Linux only";

const WAYLAND: &[u8] = b"Server-side decorations requested, but the Wayland server";
const X11: &[u8] = b"X11 ChangeProperty for _MOTIF_WM_HINTS failed";

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Decorations {
   pub wayland: usize,
   pub x11:     usize,
}

pub fn decorations(ix: &Index<'_>) -> Found<Decorations> {
   if ix.image.format != phoenix_hook::image::Format::Elf {
      return Err(LINUX_ONLY.to_owned());
   }
   Ok(Decorations {
      wayland: ix
         .literal(WAYLAND)
         .one("Wayland request_decorations")?
         .start,
      x11:     ix.literal(X11).one("X11 request_decorations")?.start,
   })
}
