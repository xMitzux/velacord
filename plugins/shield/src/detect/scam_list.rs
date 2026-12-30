use super::links::is_official;

pub const LIST_URL: &str = "https://phish.sinking.yachts/v2/all";
pub const IDENTITY: &str = "Shield, a plugin of Velacord";
pub const MAX_AGE_MS: u64 = 12 * 60 * 60 * 1000;
pub const CHECK_EVERY_MS: u32 = 60 * 60 * 1000;
pub const MIN_PLAUSIBLE: usize = 1000;

const DIGITS: usize = 11;
const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

#[derive(Default)]
pub struct ScamList {
   hosts:          Vec<u64>,
   pub fetched_at: u64,
}

impl ScamList {
   pub fn from_list(body: &str, fetched_at: u64) -> Option<Self> {
      let mut rest = body.trim().strip_prefix('[')?.strip_suffix(']')?;
      let mut hosts = Vec::with_capacity(rest.bytes().filter(|byte| *byte == b',').count() + 1);
      while let Some((_, from)) = rest.split_once('"') {
         let end = from.find('"')?;
         let host = from[..end].trim().to_lowercase();
         if host.len() < 254 && host.contains('.') && !host.contains('\\') && !is_official(&host) {
            hosts.push(fingerprint(&host));
         }
         rest = &from[end + 1..];
      }
      Some(Self::new(hosts, fetched_at))
   }

   fn new(mut hosts: Vec<u64>, fetched_at: u64) -> Self {
      hosts.sort_unstable();
      hosts.dedup();
      Self { hosts, fetched_at }
   }

   pub fn len(&self) -> usize {
      self.hosts.len()
   }

   pub fn is_empty(&self) -> bool {
      self.hosts.is_empty()
   }

   pub fn is_scam_host(&self, host: &str) -> bool {
      if self.hosts.is_empty() {
         return false;
      }
      let mut rest = host;
      while let Some((_, parent)) = rest.split_once('.') {
         if self.hosts.binary_search(&fingerprint(rest)).is_ok() {
            return true;
         }
         rest = parent;
      }
      false
   }

   pub fn to_json(&self) -> String {
      let head = format!("{{\"fetchedAt\":{},\"hosts\":\"", self.fetched_at);
      let mut out = String::with_capacity(head.len() + self.hosts.len() * DIGITS + 2);
      out.push_str(&head);
      for host in &self.hosts {
         out.extend((0..DIGITS).map(|at| char::from(ALPHABET[(host >> (6 * at) & 63) as usize])));
      }
      out.push_str("\"}");
      out
   }

   pub fn from_json(text: &str) -> Option<Self> {
      let (fetched_at, rest) = text
         .trim()
         .strip_prefix("{\"fetchedAt\":")?
         .split_once(',')?;
      let fetched_at = fetched_at.trim().parse().ok()?;
      let list = if let Some(domains) = rest.strip_prefix("\"domains\":") {
         Self::from_list(domains.strip_suffix('}')?, fetched_at)?
      } else {
         let packed = rest
            .strip_prefix("\"hosts\":\"")?
            .strip_suffix("\"}")?
            .as_bytes();
         let mut hosts = Vec::with_capacity(packed.len() / DIGITS);
         for digits in packed.chunks(DIGITS) {
            hosts.push(unpacked(digits)?);
         }
         Self::new(hosts, fetched_at)
      };
      (!list.is_empty()).then_some(list)
   }
}

fn unpacked(digits: &[u8]) -> Option<u64> {
   if digits.len() != DIGITS {
      return None;
   }
   digits.iter().rev().try_fold(0u64, |value, digit| {
      let bits = match digit {
         b'A'..=b'Z' => digit - b'A',
         b'a'..=b'z' => digit - b'a' + 26,
         b'0'..=b'9' => digit - b'0' + 52,
         b'-' => 62,
         b'_' => 63,
         _ => return None,
      };
      Some(value << 6 | u64::from(bits))
   })
}

fn fingerprint(host: &str) -> u64 {
   host.bytes().fold(0xCBF2_9CE4_8422_2325, |hash, byte| {
      (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01B3)
   })
}
