use phoenix_hook::image::Image;

use crate::{
   Found,
   index::{
      CodeMap,
      Native,
      Op,
      Step,
   },
};

const LONGEST: usize = 4;
const X86_WORD: usize = 8;

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct PatchOfCode {
   pub site:    usize,
   pub len:     usize,
   pub shipped: [u8; LONGEST],
   pub patched: [u8; LONGEST],
}

impl PatchOfCode {
   pub(crate) fn at(ix: &CodeMap<'_>, site: usize, code: &[u8]) -> Found<Self> {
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

   pub(crate) fn always(ix: &CodeMap<'_>, branch: &Step) -> Found<Self> {
      const JMP_SHORT: [u8; 1] = [0xEB];
      const NOP_JMP_NEAR: [u8; 2] = [0x90, 0xE9];
      let Op::Fork(target) = branch.op else {
         return Err(format!("no branch at {:#x}", branch.at));
      };
      if let Native::Arm64(_) = branch.native {
         return Self::at(ix, branch.at, &arm64_jump(branch.at, target)?.to_le_bytes());
      }
      match ix.bytes(branch.at) {
         Some([0x70..=0x7F, _]) => Self::at(ix, branch.at, &JMP_SHORT),
         Some([0x0F, 0x80..=0x8F]) => Self::at(ix, branch.at, &NOP_JMP_NEAR),
         _ => Err(format!("{:#x} should be a conditional jump", branch.at)),
      }
   }

   pub(crate) const fn straddles(&self) -> bool {
      self.site % X86_WORD + self.len > X86_WORD
   }
}

pub(super) fn arm64_jump(site: usize, target: usize) -> Found<u32> {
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
pub unsafe fn apply_patches(
   image: &Image<'static>,
   patches: &[PatchOfCode],
   on: bool,
) -> Result<(), phoenix_hook::Error> {
   let write = |patch: &PatchOfCode| unsafe {
      let code = if on { &patch.patched } else { &patch.shipped };
      image.write_code(patch.site, &code[..patch.len])
   };
   let mut patches = patches.iter();
   if on {
      patches.try_for_each(write)
   } else {
      patches.rev().try_for_each(write)
   }
}

#[cfg(test)]
mod tests {
   #[test]
   fn an_arm_branch_spans_128_mib_each_way() {
      const SITE: usize = 0x4000_0000;
      const SPAN: usize = 0x800_0000;
      let branches = [
         (SITE, Some(0x1400_0000)),
         (SITE + 12, Some(0x1400_0003)),
         (SITE - 4, Some(0x17FF_FFFF)),
         (SITE + SPAN - 4, Some(0x15FF_FFFF)),
         (SITE - SPAN, Some(0x1600_0000)),
         (SITE + SPAN, None),
         (SITE - SPAN - 4, None),
         (SITE + 6, None),
      ];
      for (target, branch) in branches {
         assert_eq!(super::arm64_jump(SITE, target).ok(), branch, "{target:#x}");
      }
   }
}
