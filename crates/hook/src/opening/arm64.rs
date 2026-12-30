use crate::{
   arm64::{
      Insn,
      decode,
      decode_each,
   },
   image::Image,
   words::Code,
};

pub const WORDS: usize = 4;
pub const JUMP: usize = WORDS * 4;

const EXITS: [u32; 2] = [17, 16];

enum Literal {
   Number(u32),
   Vector(u32),
   Hint,
}

fn literal(word: u32) -> Option<Literal> {
   if word & 0x3B00_0000 != 0x1800_0000 {
      return None;
   }
   let vector = word >> 26 & 1 == 1;
   Some(match (vector, word >> 30) {
      (false, 0) => Literal::Number(0xB940_0000),
      (false, 1) => Literal::Number(0xF940_0000),
      (false, 2) => Literal::Number(0xB980_0000),
      (true, 0) => Literal::Vector(0xBD40_0000),
      (true, 1) => Literal::Vector(0xFD40_0000),
      (true, 2) => Literal::Vector(0x3DC0_0000),
      _ => Literal::Hint,
   })
}

fn literal_at(word: u32, pc: usize) -> usize {
   let words = (word << 8).cast_signed() >> 13;
   pc.wrapping_add_signed(words as isize * 4)
}

fn sets(word: u32, register: u32) -> bool {
   let named = |at: u32| word >> at & 31 == register;
   let (first, base, second, status) = (named(0), named(5), named(10), named(16));
   match word >> 25 & 0xF {
      0x5 | 0x7 | 0x8 | 0x9 | 0xD | 0xF => first,
      0x4 | 0x6 | 0xC | 0xE => {
         let vector = word >> 26 & 1 == 1;
         let pair = word & 0x3A00_0000 == 0x2800_0000;
         let exclusive = word & 0x3F00_0000 == 0x0800_0000;
         let atomic = word & 0x3B20_0C00 == 0x3820_0000;
         base || !vector && (first || pair && second || exclusive && (second || status) || atomic && status)
      },
      0xA | 0xB => word & 0xFFF0_0000 == 0xD530_0000 && first,
      _ => false,
   }
}

fn exit_register(words: [u32; WORDS]) -> Option<u32> {
   EXITS.into_iter().find(|register| words.iter().all(|word| !sets(*word, *register)))
}

pub fn rewritten(words: [u32; WORDS], target: usize) -> Result<(Vec<u8>, [usize; WORDS]), String> {
   let exit = exit_register(words).ok_or("it needs both registers a way back could use")?;
   let index = |to: usize| (to.wrapping_sub(target) / 4 < WORDS).then(|| to.wrapping_sub(target) / 4);
   let mut code = Code::default();
   let mut starts = [0; WORDS];
   let mut branches = Vec::new();
   for (at, word) in words.into_iter().enumerate() {
      let pc = target + at * 4;
      starts[at] = code.len();
      match decode(word, pc) {
         Insn::B { target: to } if index(to).is_none() => {
            code.number(exit, to).jump_to(exit);
         },
         Insn::Bl { target: to } if index(to).is_none() => {
            code.number(exit, to).call_to(exit);
         },
         Insn::B { target: to } | Insn::Bl { target: to } => {
            branches.push((code.len(), to, 0x03FF_FFFF, 0));
            code.word(word & 0xFC00_0000);
         },
         Insn::BCond { target: to, .. } | Insn::Cbz { target: to, .. } => {
            branches.push((code.len(), to, 0x7_FFFF, 5));
            code.word(word & 0xFF00_001F);
         },
         Insn::Tbz { target: to, .. } => {
            branches.push((code.len(), to, 0x3FFF, 5));
            code.word(word & 0xFFF8_001F);
         },
         Insn::Adr { rd, target: to } if index(to).is_none() => {
            code.number(rd.into(), to);
         },
         Insn::Adrp { rd, page } => {
            code.number(rd.into(), page);
         },
         Insn::Adr { .. } => return Err("it takes the address of its first instructions".to_owned()),
         _ => {
            let from = literal_at(word, pc);
            match literal(word) {
               None => _ = code.word(word),
               Some(Literal::Hint) => {},
               Some(_) if index(from).is_some() => {
                  return Err("it reads its first instructions".to_owned());
               },
               Some(Literal::Number(load)) => {
                  let to = word & 31;
                  if to == 31 {
                     return Err(format!("{word:08x} only works at its old place"));
                  }
                  code.number(to, from).word(load | to << 5 | to);
               },
               Some(Literal::Vector(load)) => {
                  code.number(exit, from).word(load | exit << 5 | word & 31);
               },
            }
         },
      }
   }
   code.number(exit, target + JUMP).jump_to(exit);
   for (at, to, mask, shift) in branches {
      let lands = match index(to) {
         Some(index) => starts[index],
         None => {
            let lands = code.len();
            code.number(exit, to).jump_to(exit);
            lands
         },
      };
      let words = (lands as i32 - at as i32).cast_unsigned() & mask;
      code.change(at, words << shift);
   }
   Ok((code.finish(), starts.map(|start| start * 4)))
}

pub fn first_words(code: &[u8]) -> Option<[u32; WORDS]> {
   let words = code.first_chunk::<JUMP>()?.as_chunks::<4>().0;
   Some([words[0], words[1], words[2], words[3]].map(u32::from_le_bytes))
}

pub fn jumps_back(image: &Image<'_>, target: usize, end: usize) -> Option<usize> {
   use Insn::{
      B,
      BCond,
      Cbz,
      Tbz,
   };
   let rest = image.read(target + JUMP, end.checked_sub(target + JUMP)?)?;
   let inside = target + 1..target + JUMP;
   let lands = |(_, instruction): &(usize, Insn)| match instruction {
      B { target } | BCond { target, .. } | Cbz { target, .. } | Tbz { target, .. } => inside.contains(target),
      _ => false,
   };
   decode_each(rest, target + JUMP).find(lands).map(|(at, _)| at)
}

pub fn takes_hook(image: &Image<'_>, target: usize, end: usize) -> Result<(), String> {
   let refused = |reason: String| format!("{target:#x} takes no hook: {reason}");
   let size = end.saturating_sub(target);
   if size < JUMP {
      return Err(refused(format!("it has only {size} bytes")));
   }
   let words = image.read(target, JUMP).and_then(first_words);
   rewritten(words.ok_or_else(|| refused("nothing is mapped there".to_owned()))?, target).map_err(refused)?;
   match jumps_back(image, target, end) {
      Some(from) => Err(refused(format!("{from:#x} jumps back into its first instructions"))),
      None => Ok(()),
   }
}

#[cfg(test)]
mod tests {
   use std::borrow::Cow;

   use super::*;
   use crate::{
      image::{
         Format,
         MappedPart,
      },
      words::NOP,
   };

   const AT: usize = 0x1_0000_4000;
   const RET: u32 = 0xD65F_03C0;

   fn moved(words: [u32; WORDS]) -> (Vec<u32>, [usize; WORDS]) {
      let (code, starts) = rewritten(words, AT).unwrap();
      (code.as_chunks::<4>().0.iter().map(|word| u32::from_le_bytes(*word)).collect(), starts)
   }

   fn number(code: &[u32], at: usize) -> usize {
      let from = at + (code[at] >> 5 & 0x7_FFFF) as usize;
      code[from] as usize | (code[from + 1] as usize) << 32
   }

   #[test]
   fn plain_instructions_move_and_lead_back() {
      let words = [0xD100_83FF, 0xA901_7BFD, 0x9100_43FD, 0xAA00_03E1];
      let (code, starts) = moved(words);
      assert_eq!((&code[..4], starts), (&words[..], [0, 4, 8, 12]));
      assert_eq!((code[4] & 0xFF00_001F, number(&code, 4), code[5]), (0x5800_0011, AT + 16, 0xD61F_0220));
   }

   #[test]
   fn the_way_back_avoids_what_the_opening_sets() {
      let (code, _) = moved([0xD280_0011, NOP, NOP, NOP]);
      assert_eq!((code[4] & 31, code[5]), (16, 0xD61F_0200));
      let both = rewritten([0xD280_0011, 0xD280_0010, NOP, NOP], AT);
      assert_eq!(both.unwrap_err(), "it needs both registers a way back could use");
      assert!(sets(0xA940_47F0, 16) && sets(0xA940_47F0, 17), "ldp x16, x17, [sp]");
   }

   #[test]
   fn addresses_become_numbers() {
      let (code, starts) = moved([0x9000_0008, 0x1000_0800, 0x5800_0801, 0x1C00_0802]);
      assert_eq!((code[0] & 31, number(&code, 0)), (8, AT));
      assert_eq!((code[1] & 31, number(&code, 1)), (0, AT + 4 + 0x100));
      assert_eq!((number(&code, 2), code[3]), (AT + 8 + 0x100, 0xF940_0021));
      assert_eq!((number(&code, 4), code[5]), (AT + 12 + 0x100, 0xBD40_0222));
      assert_eq!(starts, [0, 4, 8, 16]);
   }

   #[test]
   fn branches_keep_their_targets() {
      let (code, starts) = moved([0x9400_0040, 0xB400_0800, 0x5400_0041, 0x1400_0100]);
      assert_eq!((number(&code, 0), code[1]), (AT + 0x100, 0xD63F_0220));
      assert_eq!(starts, [0, 8, 12, 16]);
      let lands = |at: usize| at + (code[at] >> 5 & 0x7_FFFF) as usize;
      assert_eq!(number(&code, lands(2)), AT + 4 + 0x100);
      assert_eq!(number(&code, lands(3)), AT + 8 + 8);
      assert_eq!((number(&code, 4), code[5]), (AT + 12 + 0x400, 0xD61F_0220));
      let (inside, _) = moved([NOP, NOP, NOP, 0x17FF_FFFD]);
      assert_eq!(inside[3], 0x17FF_FFFD);
   }

   #[test]
   fn what_reads_its_own_code_is_refused() {
      assert!(rewritten([0x1000_0040, NOP, NOP, NOP], AT).unwrap_err().contains("takes the address"));
      assert!(rewritten([0x5800_0041, NOP, NOP, NOP], AT).unwrap_err().contains("reads its first"));
   }

   #[test]
   fn a_function_takes_a_hook_when_nothing_jumps_back() {
      let image = |words: &[u32]| {
         let mut image = Image::new("", Format::MachO);
         let bytes = words.iter().flat_map(|word| word.to_le_bytes()).collect();
         image.segments.push(MappedPart { addr: AT, bytes: Cow::Owned(bytes), holds_code: true, writable: false });
         image
      };
      let whole = image(&[NOP, NOP, NOP, NOP, 0xB5FF_FF80, RET]);
      assert_eq!(takes_hook(&whole, AT, AT + 24), Ok(()));
      assert!(takes_hook(&whole, AT, AT + 12).unwrap_err().ends_with("it has only 12 bytes"));
      let back = image(&[NOP, NOP, NOP, NOP, 0xB5FF_FFA0, RET]);
      assert!(takes_hook(&back, AT, AT + 24).unwrap_err().ends_with("0x100004010 jumps back into its first instructions"));
   }
}
