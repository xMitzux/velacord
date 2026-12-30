use super::{
   Moved,
   arm64::{
      self,
      JUMP,
   },
};
use crate::{
   exec,
   image::Image,
   process,
};

const LOAD_AND_JUMP: [u32; 2] = [0x5800_0051, 0xD61F_0220];

pub fn halfway(target: usize, jump: [u8; JUMP]) -> Vec<(usize, usize)> {
   let detour = jump.last_chunk().map(|detour| usize::from_le_bytes(*detour));
   detour.map(|detour| (target + 4, detour)).into_iter().collect()
}

pub fn moved(image: Option<&Image<'_>>, target: usize, detour: usize) -> Result<Moved, String> {
   if let Some(image) = image
      && let Some((_, end)) = image.ends_of_function(target)
   {
      if end < target + JUMP {
         return Err(format!("it has only {} bytes", end - target));
      }
      if let Some(from) = arm64::jumps_back(image, target, end) {
         return Err(format!("{from:#x} jumps back into its first instructions"));
      }
   }
   let words = process::copy_from_process(target, JUMP).and_then(|bytes| arm64::first_words(&bytes));
   let words = words.filter(|_| target.is_multiple_of(4)).ok_or("there are no instructions")?;
   let (code, starts) = arm64::rewritten(words, target)?;
   let original = exec::store(&code).ok_or("there is no memory for its first instructions")?;

   let mut jump = [0; JUMP];
   jump[..4].copy_from_slice(&LOAD_AND_JUMP[0].to_le_bytes());
   jump[4..8].copy_from_slice(&LOAD_AND_JUMP[1].to_le_bytes());
   jump[8..].copy_from_slice(&detour.to_le_bytes());
   let steps = (0..).step_by(4).zip(starts).skip(1);
   Ok(Moved { original, jump, steps: steps.map(|(at, start)| (target + at, original + start)).collect() })
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn a_thread_between_the_two_jump_instructions_goes_on_to_the_detour() {
      const DETOUR: usize = 0x1234_5678_9ABC;
      let words = [0xD503_201F_u32; 5].map(u32::to_le_bytes).concat();
      let target = exec::store(&words).unwrap();
      let moved = moved(None, target, DETOUR).unwrap();
      assert_eq!(halfway(target, moved.jump), [(target + 4, DETOUR)]);
      let start = moved.original;
      assert_eq!(moved.steps, [(target + 4, start + 4), (target + 8, start + 8), (target + 12, start + 12)]);
   }
}
