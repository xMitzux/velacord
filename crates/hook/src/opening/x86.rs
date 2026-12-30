use iced_x86::{
   Decoder,
   DecoderOptions,
   FlowControl,
   Instruction,
};

use crate::{
   image::Image,
   x86::{
      self,
      distance,
   },
};

pub const JUMP: usize = 5;
pub const LONGEST: usize = 15;
pub const MOST: usize = JUMP * 6 + LONGEST + JUMP;
pub const JUMP_NEAR: u8 = 0xE9;
pub const PADDING: [u8; 2] = [0xCC, 0x90];

struct Step {
   instruction: Instruction,
   bytes:       Vec<u8>,
   distance_at: Option<usize>,
}

pub struct Rewritten {
   pub code:    Vec<u8>,
   pub steps:   Vec<(usize, usize)>,
   pub covered: usize,
}

fn steps(code: &[u8], target: usize) -> Result<Vec<Step>, String> {
   let mut decoder = Decoder::with_ip(64, code, target as u64, DecoderOptions::NONE);
   let (mut steps, mut covered) = (Vec::new(), 0);
   while covered < JUMP {
      let instruction = decoder.can_decode().then(|| decoder.decode());
      let known = instruction.filter(|instruction| !instruction.is_invalid());
      let instruction = known.ok_or_else(|| format!("byte {covered} is not a known instruction"))?;
      let offsets = decoder.get_constant_offsets(&instruction);
      let distance_at = instruction.is_ip_rel_memory_operand().then(|| offsets.displacement_offset());
      let bytes = code[covered..covered + instruction.len()].to_vec();
      covered += instruction.len();
      let calls = matches!(instruction.flow_control(), FlowControl::Call | FlowControl::IndirectCall);
      if calls && covered < JUMP {
         return Err("it calls something right at the start".to_owned());
      }
      steps.push(Step { instruction, bytes, distance_at });
      if x86::leaves(&instruction) && covered < JUMP {
         let free = code.get(covered..JUMP).is_some_and(|rest| rest.iter().all(|byte| PADDING.contains(byte)));
         return if free { Ok(steps) } else { Err(format!("it ends after {covered} bytes")) };
      }
   }
   Ok(steps)
}

fn widened(step: &Step) -> Result<Vec<u8>, String> {
   use FlowControl::{
      Call,
      ConditionalBranch,
      UnconditionalBranch,
   };
   match (step.instruction.flow_control(), step.bytes.as_slice()) {
      (UnconditionalBranch, [0xEB | 0xE9, ..]) => Ok(vec![JUMP_NEAR]),
      (Call, [0xE8, ..]) => Ok(vec![0xE8]),
      (ConditionalBranch, [short @ 0x70..=0x7F, _]) => Ok(vec![0x0F, short + 0x10]),
      (ConditionalBranch, [0x0F, near @ 0x80..=0x8F, ..]) => Ok(vec![0x0F, *near]),
      _ => Err(format!("{:02x?} only works at its old place", step.bytes)),
   }
}

pub fn rewritten(code: &[u8], target: usize, at: usize) -> Result<Rewritten, String> {
   let too_far = || "it refers to something too far away".to_owned();
   let steps = steps(code, target)?;
   let mut code = Vec::with_capacity(MOST);
   let mut starts = Vec::with_capacity(steps.len());
   let mut branches = Vec::new();
   for step in &steps {
      starts.push(at + code.len());
      let branch = step.instruction.near_branch_target() as usize;
      if branch != 0 {
         code.extend(widened(step)?);
         branches.push((code.len(), branch));
         code.extend([0; 4]);
         continue;
      }
      let start = code.len();
      code.extend_from_slice(&step.bytes);
      if let Some(field) = step.distance_at {
         let to = step.instruction.ip_rel_memory_address() as usize;
         let to = distance(at + code.len(), to).ok_or_else(too_far)?;
         code[start + field..start + field + 4].copy_from_slice(&to);
      }
   }

   let last = steps.last().map(|step| &step.instruction).ok_or("it is empty")?;
   let next = last.next_ip() as usize;
   for (field, to) in branches {
      let inside = steps.iter().position(|step| step.instruction.ip() as usize == to);
      let to = match inside {
         Some(index) => starts[index],
         None if (target..next).contains(&to) => {
            return Err("it jumps into one of its first instructions".to_owned());
         },
         None => to,
      };
      code[field..field + 4].copy_from_slice(&distance(at + field + 4, to).ok_or_else(too_far)?);
   }
   if !x86::leaves(last) {
      code.push(JUMP_NEAR);
      code.extend(distance(at + code.len() + 4, next).ok_or("the way back is too far")?);
   }
   let moved = steps.iter().zip(starts).skip(1).map(|(step, start)| (step.instruction.ip() as usize, start));
   Ok(Rewritten {
      code,
      steps: moved.filter(|(from, _)| *from < target + JUMP).collect(),
      covered: next - target,
   })
}

pub fn jumps_back(image: &Image<'_>, target: usize) -> Option<usize> {
   let end = match image.ends_of_function(target) {
      Some((_, end)) => end,
      None => x86::end_of_leaf(image, target)?,
   };
   let code = image.read(target, end.checked_sub(target)?)?;
   let inside = target + 1..target + JUMP;
   let mut opening = 0;
   let mut outside = x86::instructions(code, target).filter(|instruction| {
      let covers = opening < JUMP;
      opening += instruction.len();
      !covers
   });
   let lands = |instruction: &Instruction| inside.contains(&(instruction.near_branch_target() as usize));
   outside.find(lands).map(|instruction| instruction.ip() as usize)
}

pub fn takes_hook(image: &Image<'_>, target: usize) -> Result<usize, String> {
   const NEAR: usize = 0x1000_0000;

   let refused = |reason: String| format!("{target:#x} takes no hook: {reason}");
   if let Some((start, _)) = image.ends_of_function(target).filter(|(start, _)| *start != target) {
      return Err(refused(format!("it belongs to the function at {start:#x}")));
   }
   let code = (JUMP..=JUMP + LONGEST).rev().find_map(|len| image.read(target, len));
   let code = code.ok_or_else(|| refused("nothing is mapped there".to_owned()))?;
   let moved = rewritten(code, target, target.wrapping_add(NEAR)).map_err(refused)?;
   match jumps_back(image, target) {
      Some(from) => Err(refused(format!("{from:#x} jumps back into its first instructions"))),
      None => Ok(moved.covered),
   }
}

#[cfg(test)]
mod tests {
   use std::borrow::Cow;

   use super::*;
   use crate::image::{
      Format,
      MappedPart,
   };

   const AT: usize = 0x1_4000_1000;
   const MOVED: usize = 0x1_4100_0000;

   fn texts(code: &[u8], at: usize) -> Vec<String> {
      x86::disasm(code, at, usize::MAX).into_iter().map(|line| line.text).collect()
   }

   fn moved(code: &[u8]) -> Vec<String> {
      texts(&rewritten(code, AT, MOVED).unwrap().code, MOVED)
   }

   fn refusal(code: &[u8]) -> String {
      rewritten(code, AT, MOVED).map(|_| ()).unwrap_err()
   }

   #[test]
   fn whole_instructions_move_and_lead_back() {
      let code = [0x55, 0x48, 0x89, 0xE5, 0x48, 0x83, 0xEC, 0x20, 0x90];
      let opening = rewritten(&code, AT, MOVED).unwrap();
      assert_eq!(texts(&opening.code, MOVED), ["push rbp", "mov rbp,rsp", "sub rsp,20h", "jmp 0000000140001008h"]);
      assert_eq!(opening.covered, 8);
      assert_eq!(opening.steps, [(AT + 1, MOVED + 1), (AT + 4, MOVED + 4)]);
   }

   #[test]
   fn what_is_relative_keeps_its_target() {
      let load = [0x48, 0x8B, 0x05, 0x10, 0, 0, 0, 0xC3];
      assert_eq!(moved(&load), ["mov rax,[140001017h]", "jmp 0000000140001007h"]);
      let compare = [0x80, 0x3D, 0x10, 0, 0, 0, 7, 0xC3];
      assert_eq!(moved(&compare)[0], "cmp byte ptr [140001017h],7");
      let call = [0x90, 0xE8, 0x10, 0, 0, 0, 0xC3];
      assert_eq!(moved(&call)[1], "call 0000000140001016h");
      let jump = [0xEB, 0x10, 0xCC, 0xCC, 0xCC];
      assert_eq!(moved(&jump), ["jmp 0000000140001012h"]);
   }

   #[test]
   fn short_branches_grow() {
      let code = [0x85, 0xC9, 0x74, 0x10, 0x31, 0xC0, 0xC3];
      let expected = ["test ecx,ecx", "je 0000000140001014h", "xor eax,eax", "jmp 0000000140001006h"];
      assert_eq!(moved(&code), expected);
      let again = [0xFF, 0xC9, 0x75, 0xFC, 0x31, 0xC0, 0xC3];
      assert_eq!(moved(&again)[1], "jne 0000000141000000h");
   }

   #[test]
   fn short_functions_need_free_bytes_behind_them() {
      assert_eq!(moved(&[0x31, 0xC0, 0xC3, 0xCC, 0xCC]), ["xor eax,eax", "ret"]);
      assert_eq!(refusal(&[0x31, 0xC0, 0xC3, 0xCC, 0x55]), "it ends after 3 bytes");
      assert_eq!(refusal(&[0x31, 0xC0, 0xC3]), "it ends after 3 bytes");
   }

   #[test]
   fn what_cannot_move_is_refused() {
      assert_eq!(refusal(&[0xFF, 0xD1, 0x31, 0xC0, 0xC3]), "it calls something right at the start");
      assert_eq!(refusal(&[0xE3, 0x10, 0x31, 0xC0, 0x90]), "[e3, 10] only works at its old place");
      assert_eq!(refusal(&[0x90, 0x06, 0x90, 0x90, 0x90]), "byte 1 is not a known instruction");
      assert_eq!(refusal(&[0xEB, 0x01, 0xB8, 1, 0]), "it ends after 2 bytes");
      assert_eq!(refusal(&[0x74, 0x01, 0xB8, 1, 0, 0, 0]), "it jumps into one of its first instructions");
      let far = rewritten(&[0xE8, 0, 0, 0, 0], AT, AT + 0x1_0000_0000).map(|_| ()).unwrap_err();
      assert_eq!(far, "it refers to something too far away");
   }

   #[test]
   fn a_function_that_jumps_back_takes_no_hook() {
      let image = |code: &[u8]| {
         let mut image = Image::new("", Format::Pe);
         let mut bytes = code.to_vec();
         bytes.resize(0x2000, 0xCC);
         image.segments.push(MappedPart { addr: AT, bytes: Cow::Owned(bytes), holds_code: true, writable: false });
         image
      };
      let mut code = [0xFF, 0xC9, 0x83, 0xC0, 1, 0x85, 0xC9, 0x75, 0xF7, 0xC3];
      assert_eq!(takes_hook(&image(&code), AT), Ok(5));
      code[8] = 0xF9;
      let refused = takes_hook(&image(&code), AT).unwrap_err();
      assert_eq!(refused, "0x140001000 takes no hook: 0x140001007 jumps back into its first instructions");
      assert!(takes_hook(&image(&code), AT - 1).unwrap_err().ends_with("nothing is mapped there"));
   }
}
