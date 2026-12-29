use hmac_sha256::HMAC;
use velacord_sdk::app;

pub const PIN_ROUNDS: u32 = 150_000;
const ROUNDS_PER_SLICE: u32 = 10_000;
const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn to_b64(bytes: &[u8]) -> String {
   let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
   for chunk in bytes.chunks(3) {
      let group = chunk.iter().enumerate().fold(0u32, |acc, (at, &byte)| {
         acc | u32::from(byte) << (16 - 8 * at)
      });
      for at in 0..4 {
         if at <= chunk.len() {
            out.push(char::from(
               ALPHABET[(group >> (18 - 6 * at) & 0x3F) as usize],
            ));
         } else {
            out.push('=');
         }
      }
   }
   out
}

pub fn from_b64(text: &str) -> Option<Vec<u8>> {
   let text = text.trim_end_matches('=');
   let mut out = Vec::with_capacity(text.len() * 3 / 4);
   let mut group = 0u32;
   let mut bits = 0;
   for letter in text.bytes() {
      let value = ALPHABET.iter().position(|&known| known == letter)?;
      group = group << 6 | u32::try_from(value).ok()?;
      bits += 6;
      if bits >= 8 {
         bits -= 8;
         out.push(u8::try_from(group >> bits & 0xFF).ok()?);
      }
   }
   Some(out)
}

pub fn tag_of(key: &[u8], id: u64) -> String {
   let mac = HMAC::mac(id.to_string().as_bytes(), key);
   to_b64(&mac).chars().take(32).collect()
}

pub async fn pin_hash(pin: &str, salt: &[u8]) -> String {
   let base = HMAC::new(pin.as_bytes());
   let mut first = base.clone();
   first.update(salt);
   first.update(1u32.to_be_bytes());
   let mut link = first.finalize();
   let mut out = link;
   let mut done = 1;
   while done < PIN_ROUNDS {
      let until = (done + ROUNDS_PER_SLICE).min(PIN_ROUNDS);
      while done < until {
         let mut next = base.clone();
         next.update(link);
         link = next.finalize();
         for (byte, add) in out.iter_mut().zip(link) {
            *byte ^= add;
         }
         done += 1;
      }
      app::sleep(1).await;
   }
   to_b64(&out)
}

pub fn same(left: &str, right: &str) -> bool {
   let (left, right) = (left.as_bytes(), right.as_bytes());
   let mut diff = left.len() ^ right.len();
   for (at, &byte) in left.iter().enumerate() {
      diff |= usize::from(byte ^ right.get(at).copied().unwrap_or(0));
   }
   diff == 0
}
