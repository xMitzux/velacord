use crate::design::mixed;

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

const SHAPE: [f64; 2] = [16.0, 9.0];

#[derive(Clone, Debug, PartialEq)]
pub struct Blend {
   pub stops: Vec<(f64, u32)>,
   across:    f64,
   down:      f64,
}

impl Blend {
   pub fn corners([first, middle, last]: [u32; 3]) -> Self {
      Self {
         stops:  vec![(0.0, first), (0.5, middle), (1.0, last)],
         across: 0.5,
         down:   0.5,
      }
   }

   pub fn turned(angle: f64, stops: Vec<(f64, u32)>) -> Self {
      let (across, up) = angle.to_radians().sin_cos();
      let [across, down] = [across * SHAPE[0], -up * SHAPE[1]];
      let whole = across.abs() + down.abs();
      Self {
         stops,
         across: across / whole,
         down: down / whole,
      }
   }

   pub fn at(&self, across: f64, down: f64) -> [u8; 3] {
      let along = self
         .across
         .mul_add(across - 0.5, self.down.mul_add(down - 0.5, 0.5));
      let next = self.stops.iter().position(|(place, _)| *place >= along);
      let last = self.stops.len().saturating_sub(1);
      let next = next.unwrap_or(last);
      let [from, to] =
         [next.saturating_sub(1), next].map(|at| self.stops.get(at).copied().unwrap_or_default());
      let long = to.0 - from.0;
      let share = if long > 0.0 {
         ((along - from.0) / long).clamp(0.0, 1.0)
      } else {
         1.0
      };
      let [_, red, green, blue] = mixed(from.1, to.1, share).to_be_bytes();
      [red, green, blue]
   }

   pub fn file(&self) -> String {
      let numbers = self
         .stops
         .iter()
         .flat_map(|(place, color)| [place.to_bits(), u64::from(*color)])
         .chain([self.across, self.down].map(f64::to_bits));
      let sum = numbers
         .flat_map(u64::to_le_bytes)
         .fold(0xCBF2_9CE4_8422_2325, |sum: u64, byte| {
            (sum ^ u64::from(byte)).wrapping_mul(0x0100_0000_01B3)
         });
      format!("theme-{sum:016x}.png")
   }
}

fn share_of(at: usize, side: usize) -> f64 {
   let [at, side] = [at, side - 1].map(|number| f64::from(u16::try_from(number).unwrap_or(0)));
   at / side
}

pub fn gradient(blend: &Blend) -> Vec<u8> {
   let rows = (0..TALL)
      .flat_map(|down| {
         let row = (0..WIDE)
            .flat_map(move |across| blend.at(share_of(across, WIDE), share_of(down, TALL)));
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
      let blend = Blend::corners([0x1B_1F3B, 0x3F_2B56, 0x16_222A]);
      assert_eq!(blend.at(0.0, 0.0), [0x1B, 0x1F, 0x3B]);
      assert_eq!(blend.at(1.0, 0.0), [0x3F, 0x2B, 0x56]);
      assert_eq!(blend.at(1.0, 1.0), [0x16, 0x22, 0x2A]);
   }

   #[test]
   fn a_turned_gradient_runs_in_its_direction() {
      let up = Blend::turned(0.0, vec![(0.0, 0x10_0000), (1.0, 0x00_0010)]);
      assert_eq!(up.at(0.3, 1.0), [0x10, 0, 0]);
      assert_eq!(up.at(0.9, 0.0), [0, 0, 0x10]);
      let right = Blend::turned(90.0, up.stops.clone());
      assert_eq!(right.at(0.0, 0.2), [0x10, 0, 0]);
      assert_eq!(right.at(1.0, 0.7), [0, 0, 0x10]);
      let slanted = Blend::turned(135.0, up.stops.clone());
      assert_eq!(slanted.at(0.0, 0.0), [0x10, 0, 0]);
      assert_eq!(slanted.at(1.0, 1.0), [0, 0, 0x10]);
      assert_ne!(up.file(), right.file());
      let one = Blend::turned(0.0, vec![(0.0, 0x12_3456)]);
      assert_eq!(one.at(0.5, 0.5), [0x12, 0x34, 0x56]);
   }

   #[test]
   fn the_file_is_a_whole_png() {
      let file = gradient(&Blend::corners([0x05_070D; 3]));
      assert!(file.starts_with(&START));
      assert_eq!(file[file.len() - 8..], *b"IEND\xAE\x42\x60\x82");
      let rows = TALL * (1 + WIDE * 3);
      assert_eq!(file.len(), 8 + 25 + 12 + 2 + 5 + rows + 4 + 12);
   }
}
