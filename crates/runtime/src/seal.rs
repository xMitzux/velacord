use sha2::{
   Digest,
   Sha256,
};

const MAGIC: &[u8; 4] = b"VLC\x01";
const NONCE: usize = 16;
const MASK: &[u8; 32] = include_bytes!("seal.mask");
const LOCK: &[u8; 32] = include_bytes!("seal.lock");

fn key() -> [u8; 32] {
   let mut key = [0; 32];
   for (at, slot) in key.iter_mut().enumerate() {
      *slot = std::hint::black_box(MASK[at]) ^ LOCK[at];
   }
   key
}

fn stream(nonce: &[u8], body: &mut [u8]) {
   let key = key();
   for (block, chunk) in body.chunks_mut(32).enumerate() {
      let pad = Sha256::new()
         .chain_update(key)
         .chain_update(nonce)
         .chain_update((block as u64).to_le_bytes())
         .finalize();
      for (byte, mix) in chunk.iter_mut().zip(pad) {
         *byte ^= mix;
      }
   }
}

#[must_use]
pub fn is_sealed(bytes: &[u8]) -> bool {
   bytes.len() > MAGIC.len() + NONCE && bytes.starts_with(MAGIC)
}

#[must_use]
pub fn open(bytes: Vec<u8>) -> Vec<u8> {
   if !is_sealed(&bytes) {
      return bytes;
   }
   let (head, body) = bytes.split_at(MAGIC.len() + NONCE);
   let mut plain = body.to_vec();
   stream(&head[MAGIC.len()..], &mut plain);
   if plain.starts_with(b"\0asm") {
      plain
   } else {
      bytes
   }
}

#[must_use]
pub fn seal(plain: &[u8], nonce: [u8; NONCE]) -> Vec<u8> {
   let mut out = Vec::with_capacity(MAGIC.len() + NONCE + plain.len());
   out.extend_from_slice(MAGIC);
   out.extend_from_slice(&nonce);
   let mut body = plain.to_vec();
   stream(&nonce, &mut body);
   out.extend_from_slice(&body);
   out
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn sealed_plugins_open_back_to_the_same_bytes() {
      let plain = b"\0asm\x0d\0\x01\0velacord plugin body that is longer than one block".to_vec();
      let sealed = seal(&plain, [7; NONCE]);
      assert!(is_sealed(&sealed));
      assert!(!sealed.windows(8).any(|w| w == b"velacord"));
      assert_eq!(open(sealed), plain);
   }

   #[test]
   fn plain_plugins_pass_through() {
      let plain = b"\0asm\x0d\0\x01\0".to_vec();
      assert_eq!(open(plain.clone()), plain);
   }

   #[test]
   fn a_wrong_key_keeps_the_file_untouched() {
      let mut sealed = seal(b"\0asm\x0d\0\x01\0", [1; NONCE]);
      sealed[4] ^= 1;
      assert_eq!(open(sealed.clone()), sealed);
   }
}
