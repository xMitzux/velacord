const ROUND_CONSTANTS: [u32; 64] = [
   0x428a_2f98,
   0x7137_4491,
   0xb5c0_fbcf,
   0xe9b5_dba5,
   0x3956_c25b,
   0x59f1_11f1,
   0x923f_82a4,
   0xab1c_5ed5,
   0xd807_aa98,
   0x1283_5b01,
   0x2431_85be,
   0x550c_7dc3,
   0x72be_5d74,
   0x80de_b1fe,
   0x9bdc_06a7,
   0xc19b_f174,
   0xe49b_69c1,
   0xefbe_4786,
   0x0fc1_9dc6,
   0x240c_a1cc,
   0x2de9_2c6f,
   0x4a74_84aa,
   0x5cb0_a9dc,
   0x76f9_88da,
   0x983e_5152,
   0xa831_c66d,
   0xb003_27c8,
   0xbf59_7fc7,
   0xc6e0_0bf3,
   0xd5a7_9147,
   0x06ca_6351,
   0x1429_2967,
   0x27b7_0a85,
   0x2e1b_2138,
   0x4d2c_6dfc,
   0x5338_0d13,
   0x650a_7354,
   0x766a_0abb,
   0x81c2_c92e,
   0x9272_2c85,
   0xa2bf_e8a1,
   0xa81a_664b,
   0xc24b_8b70,
   0xc76c_51a3,
   0xd192_e819,
   0xd699_0624,
   0xf40e_3585,
   0x106a_a070,
   0x19a4_c116,
   0x1e37_6c08,
   0x2748_774c,
   0x34b0_bcb5,
   0x391c_0cb3,
   0x4ed8_aa4a,
   0x5b9c_ca4f,
   0x682e_6ff3,
   0x748f_82ee,
   0x78a5_636f,
   0x84c8_7814,
   0x8cc7_0208,
   0x90be_fffa,
   0xa450_6ceb,
   0xbef9_a3f7,
   0xc671_78f2,
];

const START: [u32; 8] = [
   0x6a09_e667,
   0xbb67_ae85,
   0x3c6e_f372,
   0xa54f_f53a,
   0x510e_527f,
   0x9b05_688c,
   0x1f83_d9ab,
   0x5be0_cd19,
];

pub struct Sha256 {
   state:   [u32; 8],
   pending: [u8; 64],
   filled:  usize,
   length:  u64,
}

impl Default for Sha256 {
   fn default() -> Self {
      Self {
         state:   START,
         pending: [0; 64],
         filled:  0,
         length:  0,
      }
   }
}

impl Sha256 {
   pub fn update(&mut self, mut bytes: &[u8]) {
      self.length = self.length.wrapping_add(bytes.len() as u64);
      if self.filled > 0 {
         let take = (64 - self.filled).min(bytes.len());
         self.pending[self.filled..self.filled + take].copy_from_slice(&bytes[..take]);
         self.filled += take;
         bytes = &bytes[take..];
         if self.filled < 64 {
            return;
         }
         let block = self.pending;
         self.compress(&block);
         self.filled = 0;
      }
      let mut blocks = bytes.chunks_exact(64);
      for block in &mut blocks {
         let mut whole = [0u8; 64];
         whole.copy_from_slice(block);
         self.compress(&whole);
      }
      let rest = blocks.remainder();
      self.pending[..rest.len()].copy_from_slice(rest);
      self.filled = rest.len();
   }

   pub fn finish(mut self) -> [u8; 32] {
      let bits = self.length.wrapping_mul(8);
      let mut tail = [0u8; 128];
      tail[..self.filled].copy_from_slice(&self.pending[..self.filled]);
      tail[self.filled] = 0x80;
      let size = if self.filled < 56 { 64 } else { 128 };
      tail[size - 8..size].copy_from_slice(&bits.to_be_bytes());
      for block in tail[..size].chunks_exact(64) {
         let mut whole = [0u8; 64];
         whole.copy_from_slice(block);
         self.compress(&whole);
      }
      let mut digest = [0u8; 32];
      for (place, word) in digest.chunks_exact_mut(4).zip(self.state) {
         place.copy_from_slice(&word.to_be_bytes());
      }
      digest
   }

   fn compress(&mut self, block: &[u8; 64]) {
      let mut schedule = [0u32; 64];
      for (word, bytes) in schedule.iter_mut().zip(block.chunks_exact(4)) {
         *word = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
      }
      for index in 16..64 {
         let early = schedule[index - 15];
         let late = schedule[index - 2];
         let small_zero = early.rotate_right(7) ^ early.rotate_right(18) ^ (early >> 3);
         let small_one = late.rotate_right(17) ^ late.rotate_right(19) ^ (late >> 10);
         schedule[index] = schedule[index - 16]
            .wrapping_add(small_zero)
            .wrapping_add(schedule[index - 7])
            .wrapping_add(small_one);
      }
      let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.state;
      for (constant, word) in ROUND_CONSTANTS.iter().zip(schedule) {
         let big_one = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
         let choice = (e & f) ^ (!e & g);
         let first = h
            .wrapping_add(big_one)
            .wrapping_add(choice)
            .wrapping_add(*constant)
            .wrapping_add(word);
         let big_zero = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
         let majority = (a & b) ^ (a & c) ^ (b & c);
         let second = big_zero.wrapping_add(majority);
         h = g;
         g = f;
         f = e;
         e = d.wrapping_add(first);
         d = c;
         c = b;
         b = a;
         a = first.wrapping_add(second);
      }
      for (kept, fresh) in self.state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
         *kept = kept.wrapping_add(fresh);
      }
   }
}

pub fn hex(digest: &[u8]) -> String {
   digest.iter().map(|byte| format!("{byte:02x}")).collect()
}
