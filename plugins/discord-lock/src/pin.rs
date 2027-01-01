use hmac_sha256::HMAC;
use velacord_sdk::{
   Tree,
   app,
   coding,
   desktop,
};

pub const LEAST: usize = 4;
pub const MOST: usize = 100;

const SALT: usize = 16;
const ROUNDS: u32 = 250_000;
const MOST_ROUNDS: u32 = 5_000_000;
const ROUNDS_AT_ONCE: u32 = 10_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pin {
   salt:   Vec<u8>,
   hash:   Vec<u8>,
   rounds: u32,
}

impl Pin {
   pub async fn new(text: &str) -> Option<Self> {
      let salt = desktop::random(SALT as u32);
      if salt.len() != SALT {
         return None;
      }
      let hash = stretched(text, &salt, ROUNDS).await.to_vec();
      Some(Self {
         salt,
         hash,
         rounds: ROUNDS,
      })
   }

   pub async fn is(&self, text: &str) -> bool {
      same(&stretched(text, &self.salt, self.rounds).await, &self.hash)
   }

   pub fn read(saved: &Tree) -> Option<Self> {
      let bytes = |name| coding::from_base64(&saved.text(name)?).filter(|bytes| !bytes.is_empty());
      let rounds = u32::try_from(saved.id("rounds")?).ok()?;
      Some(Self {
         salt:   bytes("salt")?,
         hash:   bytes("hash")?,
         rounds: (1..=MOST_ROUNDS).contains(&rounds).then_some(rounds)?,
      })
   }

   pub fn json(&self) -> String {
      format!(
         r#"{{"salt":"{}","hash":"{}","rounds":{}}}"#,
         coding::base64(&self.salt),
         coding::base64(&self.hash),
         self.rounds
      )
   }
}

struct Stretching {
   keyed: HMAC,
   link:  [u8; 32],
   whole: [u8; 32],
   left:  u32,
}

impl Stretching {
   fn new(text: &str, salt: &[u8], rounds: u32) -> Self {
      let keyed = HMAC::new(text.as_bytes());
      let mut first = keyed.clone();
      first.update(salt);
      first.update(1_u32.to_be_bytes());
      let link = first.finalize();
      Self {
         keyed,
         link,
         whole: link,
         left: rounds - 1,
      }
   }

   fn go_on(&mut self, rounds: u32) -> bool {
      let now = rounds.min(self.left);
      for _ in 0..now {
         let mut next = self.keyed.clone();
         next.update(self.link);
         self.link = next.finalize();
         for (part, more) in self.whole.iter_mut().zip(self.link) {
            *part ^= more;
         }
      }
      self.left -= now;
      self.left > 0
   }
}

async fn stretched(text: &str, salt: &[u8], rounds: u32) -> [u8; 32] {
   let mut stretching = Stretching::new(text, salt, rounds);
   while stretching.go_on(ROUNDS_AT_ONCE) {
      app::sleep(1).await;
   }
   stretching.whole
}

fn same(one: &[u8], other: &[u8]) -> bool {
   let differs = one
      .iter()
      .zip(other)
      .fold(0, |differs, (one, other)| differs | (one ^ other));
   one.len() == other.len() && differs == 0
}

pub fn refused(new: &str, repeated: &str) -> Option<&'static str> {
   let letters = new.chars().count();
   if letters < LEAST {
      Some("The PIN needs 4 characters or more")
   } else if letters > MOST {
      Some("The PIN can have 100 characters at most")
   } else if new != repeated {
      Some("The two PINs don't match")
   } else {
      None
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn the_hash_is_the_usual_pbkdf2() {
      let hash = |rounds, at_once| {
         let mut stretching = Stretching::new("password", b"salt", rounds);
         while stretching.go_on(at_once) {}
         stretching
            .whole
            .iter()
            .map(|part| format!("{part:02x}"))
            .collect::<String>()
      };
      assert_eq!(
         hash(1, 10),
         "120fb6cffcf8b32c43e7225256c4f837a86548c92ccc35480805987cb70be17b"
      );
      for at_once in [1000, 4095, 4096] {
         assert_eq!(
            hash(4096, at_once),
            "c5e478d59288c841aa530db6845c4c8d962893a001ce4e11a4963873aa98134a"
         );
      }
   }

   #[test]
   fn only_the_very_same_bytes_are_the_same() {
      assert!(same(&[1, 2, 3], &[1, 2, 3]));
      for other in [&[1, 2][..], &[1, 2, 3, 4], &[1, 2, 4], &[]] {
         assert!(!same(&[1, 2, 3], other));
      }
   }

   #[test]
   fn a_pin_is_long_enough_and_typed_twice() {
      assert!(refused("123", "123").is_some());
      assert!(refused("1234", "1235").is_some());
      assert!(refused(&"x".repeat(101), &"x".repeat(101)).is_some());
      assert_eq!(refused("1234", "1234"), None);
      assert_eq!(refused("Segel im Wind", "Segel im Wind"), None);
      assert_eq!(refused("🔒🔒🔒🔒", "🔒🔒🔒🔒"), None);
   }
}
