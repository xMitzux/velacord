const WIDE: usize = 128;
const TALL: usize = 72;
const LONGEST_BLOCK: usize = 65_535;
const START: [u8; 8] = [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1A, b'\n'];

fn checked(bytes: &[u8]) -> u32 {
   !bytes.iter().fold(u32::MAX, |sum, byte| {
      (0..8).fold(sum ^ u32::from(*byte), |sum, _| {
         if sum & 1 == 1 {
            (sum >> 1) ^ 0xEDB8_8320
         } else {
            sum >> 1
         }
      })
   })
}

fn summed(bytes: &[u8]) -> u32 {
   const MOST: u32 = 65_521;
   let [low, high] = bytes.iter().fold([1, 0], |[low, high], byte| {
      let low = (low + u32::from(*byte)) % MOST;
      [low, (high + low) % MOST]
   });
   (high << 16) | low
}

fn sized(bytes: &[u8]) -> [u8; 4] {
   u32::try_from(bytes.len()).unwrap_or(0).to_be_bytes()
}

fn chunk(name: [u8; 4], content: &[u8]) -> Vec<u8> {
   let named = [&name, content].concat();
   [
      sized(content).as_slice(),
      &named,
      &checked(&named).to_be_bytes(),
   ]
   .concat()
}

fn unpacked(bytes: &[u8]) -> Vec<u8> {
   let mut out = vec![0x78, 0x01];
   let mut blocks = bytes.chunks(LONGEST_BLOCK).peekable();
   while let Some(block) = blocks.next() {
      let long = u16::try_from(block.len()).unwrap_or(0);
      out.push(u8::from(blocks.peek().is_none()));
      out.extend(long.to_le_bytes());
      out.extend((!long).to_le_bytes());
      out.extend(block);
   }
   out.extend(summed(bytes).to_be_bytes());
   out
}

#[expect(
   clippy::cast_possible_truncation,
   clippy::cast_precision_loss,
   clippy::cast_sign_loss,
   reason = "a small picture, and every channel is held within one byte"
)]
fn between(colors: [u32; 3], across: usize, down: usize) -> [u8; 3] {
   let along = across as f32 / (WIDE - 1) as f32 + down as f32 / (TALL - 1) as f32;
   let [first, middle, last] = colors.map(u32::to_be_bytes);
   let (from, to, share) = if along < 1.0 {
      (first, middle, along)
   } else {
      (middle, last, along - 1.0)
   };
   [1, 2, 3].map(|channel| {
      let [from, to] = [from[channel], to[channel]].map(f32::from);
      (to - from).mul_add(share, from).round().clamp(0.0, 255.0) as u8
   })
}

pub fn gradient(colors: [u32; 3]) -> Vec<u8> {
   let rows = (0..TALL)
      .flat_map(|down| {
         let row = (0..WIDE).flat_map(move |across| between(colors, across, down));
         std::iter::once(0).chain(row)
      })
      .collect::<Vec<_>>();
   let [wide, tall] = [WIDE, TALL].map(|side| u32::try_from(side).unwrap_or(0).to_be_bytes());
   let about = [wide.as_slice(), &tall, &[8, 2, 0, 0, 0]].concat();
   [
      START.as_slice(),
      &chunk(*b"IHDR", &about),
      &chunk(*b"IDAT", &unpacked(&rows)),
      &chunk(*b"IEND", &[]),
   ]
   .concat()
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn sums_match_the_known_ones() {
      assert_eq!(checked(b"123456789"), 0xCBF4_3926);
      assert_eq!(checked(b"IEND"), 0xAE42_6082);
      assert_eq!(summed(b"Wikipedia"), 0x11E6_0398);
   }

   #[test]
   fn a_gradient_runs_from_corner_to_corner() {
      let colors = [0x1B_1F3B, 0x3F_2B56, 0x16_222A];
      assert_eq!(between(colors, 0, 0), [0x1B, 0x1F, 0x3B]);
      assert_eq!(between(colors, WIDE - 1, 0), [0x3F, 0x2B, 0x56]);
      assert_eq!(between(colors, WIDE - 1, TALL - 1), [0x16, 0x22, 0x2A]);
   }

   #[test]
   fn the_file_is_a_whole_png() {
      let file = gradient([0x05_070D; 3]);
      assert!(file.starts_with(&START));
      assert_eq!(file[file.len() - 8..], *b"IEND\xAE\x42\x60\x82");
      let rows = TALL * (1 + WIDE * 3);
      assert_eq!(file.len(), 8 + 25 + 12 + 2 + 5 + rows + 4 + 12);
   }
}
