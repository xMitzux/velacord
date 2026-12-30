use super::{
   Moved,
   x86::{
      self,
      JUMP,
      JUMP_NEAR,
      LONGEST,
      MOST,
      PADDING,
   },
};
use crate::{
   exec,
   image::Image,
   patch::far_jump,
   process,
   x86::distance,
};

const GATE: usize = 16;

pub const fn halfway(_: usize, _: [u8; JUMP]) -> Vec<(usize, usize)> {
   Vec::new()
}

pub fn moved(image: Option<&Image<'_>>, target: usize, detour: usize) -> Result<Moved, String> {
   let code = process::copy_from_process(target, JUMP + LONGEST).ok_or("nothing is mapped there")?;
   if let Some(from) = image.and_then(|image| x86::jumps_back(image, target)) {
      return Err(format!("{from:#x} jumps back into its first instructions"));
   }

   let lowest = image.and_then(|image| image.segments.iter().map(|segment| segment.addr).min());
   let next = target + JUMP;
   let room = exec::room_near(next, lowest.unwrap_or(target), GATE + MOST);
   let gate = room.ok_or("there is no free memory close enough")?;
   let original = gate + GATE;
   let opening = x86::rewritten(&code, target, original)?;
   let mut all = far_jump(detour);
   all.resize(GATE, PADDING[0]);
   all.extend(opening.code);
   unsafe { process::write_new_code(gate, &all) };

   let to = distance(next, detour).or_else(|| distance(next, gate)).ok_or("the detour is too far away")?;
   let [a, b, c, d] = to;
   Ok(Moved { original, jump: [JUMP_NEAR, a, b, c, d], steps: opening.steps })
}
