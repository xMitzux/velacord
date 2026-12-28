use phoenix_hook::image::Image;

use crate::{
   Found,
   index::{
      Index,
      Native,
      Op,
      Step,
   },
};

const LONGEST: usize = 4;
const X86_WORD: usize = 8;

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct CodePatch {
   pub site:    usize,
   pub len:     usize,
   pub shipped: [u8; LONGEST],
   pub patched: [u8; LONGEST],
}

impl CodePatch {
   pub(crate) fn at(ix: &Index<'_>, site: usize, code: &[u8]) -> Found<Self> {
      let now = ix
         .image
         .read(site, code.len())
         .ok_or_else(|| format!("no code at {site:#x}"))?;
      let padded = |bytes: &[u8]| {
         let mut word = [0; LONGEST];
         word[..bytes.len()].copy_from_slice(bytes);
         word
      };
      Ok(Self {
         site,
         len: code.len(),
         shipped: padded(now),
         patched: padded(code),
      })
   }

   #[cfg(desktop_locators)]
   pub(crate) fn always(ix: &Index<'_>, branch: &Step) -> Found<Self> {
      const JMP_SHORT: [u8; 1] = [0xEB];
      const NOP_JMP_NEAR: [u8; 2] = [0x90, 0xE9];
      let Op::Branch(target) = branch.op else {
         return Err(format!("no branch at {:#x}", branch.at));
      };
      if let Native::Arm64(_) = branch.native {
         return Self::at(ix, branch.at, &arm64_b(branch.at, target)?.to_le_bytes());
      }
      match ix.bytes(branch.at) {
         Some([0x70..=0x7F, _]) => Self::at(ix, branch.at, &JMP_SHORT),
         Some([0x0F, 0x80..=0x8F]) => Self::at(ix, branch.at, &NOP_JMP_NEAR),
         _ => Err(format!("no conditional jump at {:#x}", branch.at)),
      }
   }

   pub(crate) const fn straddles(&self) -> bool {
      self.site % X86_WORD + self.len > X86_WORD
   }
}

#[cfg(desktop_locators)]
pub(super) fn arm64_b(site: usize, target: usize) -> Found<u32> {
   const B: u32 = 0x1400_0000;
   const OFFSET_BITS: u32 = 26;
   let words = target.wrapping_sub(site).cast_signed() / 4;
   let reach = 1_isize << (OFFSET_BITS - 1);
   if !(target ^ site).is_multiple_of(4) || !(-reach..reach).contains(&words) {
      return Err(format!("a branch at {site:#x} can't reach {target:#x}"));
   }
   let low = words.cast_unsigned() & ((1 << OFFSET_BITS) - 1);
   u32::try_from(low)
      .map(|low| B | low)
      .map_err(|err| err.to_string())
}

#[cfg(any(unix, windows))]
pub unsafe fn apply_all(
   image: &Image<'static>,
   patches: &[CodePatch],
   on: bool,
) -> Result<(), phoenix_hook::Error> {
   let write = |patch: &CodePatch, code: &[u8; LONGEST]| unsafe {
      image.write_code(patch.site, &code[..patch.len])
   };
   if on {
      for patch in patches {
         write(patch, &patch.patched)?;
      }
   } else {
      for patch in patches.iter().rev() {
         write(patch, &patch.shipped)?;
      }
   }
   Ok(())
}

#[cfg(all(test, desktop_locators))]
mod tests {
   use super::arm64_b;

   #[test]
   fn branches_reach_both_ways_and_no_further() {
      assert_eq!(arm64_b(0x1000, 0x1008), Ok(0x1400_0002));
      assert_eq!(arm64_b(0x1008, 0x1000), Ok(0x17FF_FFFE));
      assert_eq!(arm64_b(0, (1 << 27) - 4), Ok(0x15FF_FFFF));
      assert!(arm64_b(0, 1 << 27).is_err());
      assert!(arm64_b(0x1000, 0x1002).is_err());
   }
}
