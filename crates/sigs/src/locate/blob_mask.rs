use crate::{
   Found,
   index::{
      CodeMap,
      Op,
   },
   one,
};

const NAME: &[u8] = b"mana_gpui::components::blob_mask::BlobMask";
const MOST_BYTES: usize = 0x200;
const LEAST_SIZE: usize = 0x80;
const MOST_SIZE: usize = 0x800;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BlobMask {
   pub build: usize,
   pub size:  usize,
}

pub fn blob_mask(ix: &CodeMap<'_>) -> Found<BlobMask> {
   let third = ix.isa.arg(2).ok_or("no third argument register")?;
   let mut found = ix
      .text(NAME)
      .into_iter()
      .flat_map(|name| {
         ix.loaders(name..name + 1)
            .iter()
            .filter(|func| func.size() <= MOST_BYTES)
            .filter_map(|func| {
               let size = func.steps().iter().find_map(|step| {
                  match step.op {
                     Op::Imm { reg, value } if reg == third => usize::try_from(value).ok(),
                     _ => None,
                  }
               })?;
               (LEAST_SIZE..MOST_SIZE).contains(&size).then_some(BlobMask {
                  build: func.start,
                  size,
               })
            })
            .collect::<Vec<_>>()
      })
      .collect::<Vec<_>>();
   found.sort_unstable_by_key(|found| found.build);
   found.dedup();
   let found = one("BlobMask::into_any_element", &found)?;
   crate::locate::entry_hookable(ix, found.build)?;
   Ok(found)
}
