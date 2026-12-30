use hmac_sha256::HMAC;
use velacord_sdk::{
   app,
   coding,
};

pub const PIN_ROUNDS: u32 = 150_000;
const ROUNDS_PER_SLICE: u32 = 10_000;
pub fn tag_of(key: &[u8], id: u64) -> String {
   let mac = HMAC::mac(id.to_string().as_bytes(), key);
   coding::base64(&mac).chars().take(32).collect()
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
   coding::base64(&out)
}

pub fn same(left: &str, right: &str) -> bool {
   let (left, right) = (left.as_bytes(), right.as_bytes());
   let mut diff = left.len() ^ right.len();
   for (at, &byte) in left.iter().enumerate() {
      diff |= usize::from(byte ^ right.get(at).copied().unwrap_or(0));
   }
   diff == 0
}
