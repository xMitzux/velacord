use std::ops::Range;

use crate::{
   Found,
   index::CodeMap,
   pick::Pick,
};

const NAME: &[u8] = b"mana_gpui::components::blob_mask::BlobMask";
const MOST_BYTES: usize = 0x200;
const SIZES: Range<usize> = 0x80..0x800;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BlobMask {
   pub build: usize,
   pub size:  usize,
}

pub fn blob_mask(ix: &CodeMap<'_>) -> Found<BlobMask> {
   let third = ix.isa.takes(2)?;
   let names = ix.text(NAME).into_iter();
   let builders = names.flat_map(|name| ix.loaders(name..name + 1));
   let builders = builders.filter(|func| func.size() <= MOST_BYTES);
   let masks = builders.filter_map(|func| {
      let steps = func.steps();
      let mut numbers = steps.iter().filter_map(|step| step.op.constant());
      let (_, size) = numbers.find(|&(reg, _)| reg == third)?;
      let size = usize::try_from(size).ok()?;
      SIZES.contains(&size).then_some((func.start, size))
   });
   let (build, size) = masks.agreed("BlobMask::into_any_element")?;
   crate::locate::check_entry_for_hook(ix, build)?;
   Ok(BlobMask { build, size })
}
