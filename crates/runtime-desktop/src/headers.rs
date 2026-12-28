use std::ffi::c_void;

use self::{
   line::DOT,
   nodes::{
      Nodes,
      Row,
   },
};
use crate::{
   accessories::RenderedAccessory,
   gpui::Piece,
};

#[cfg(arm64_desktop)] pub mod arm64;
#[cfg(not(arm64_desktop))] mod calls;
mod line;
mod nodes;
mod people;
mod short_text;

#[cfg(not(arm64_desktop))]
pub use calls::{
   install,
   locate,
};
pub use people::{
   has_header,
   rendered,
};

const ICON_SIZE: f32 = 24.0;

fn nodes() -> Option<&'static Nodes> {
   #[cfg(arm64_desktop)]
   return arm64::nodes();
   #[cfg(not(arm64_desktop))]
   calls::nodes()
}

pub fn can_append() -> bool {
   nodes().is_some()
}

pub fn append_to_node(
   node: *mut c_void,
   items: &[RenderedAccessory],
   size: f32,
   key: u64,
) -> *mut c_void {
   nodes().map_or(node, |nodes| {
      let mut row = Row::new(nodes, node, size, key);
      row.items(items, DOT);
      row.done()
   })
}

pub fn append_pieces(
   node: *mut c_void,
   pieces: &[Piece],
   size: f32,
   [key, part]: [u64; 2],
) -> *mut c_void {
   const PER_PART: usize = 100;

   nodes().map_or(node, |nodes| {
      let before = usize::try_from(part).unwrap_or(0) * PER_PART;
      let mut row = Row::new(nodes, node, size, key).starting_at(before);
      for piece in pieces {
         row.icons(&piece.icons);
         if !piece.text.is_empty() {
            row.text(&piece.text, piece.color);
         }
      }
      row.done()
   })
}

#[cfg(x86_desktop)]
pub fn append_faces(node: *mut c_void, uris: &[&str], size: f32) -> *mut c_void {
   nodes().map_or(node, |nodes| {
      let mut row = Row::new(nodes, node, size, 0);
      row.pictures(uris);
      row.done()
   })
}
