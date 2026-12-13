#![allow(dead_code)]

const BASE58: &str = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";
const BECH32: &str = "qpzry9x8gf2tvdw0s3jn54khce6mua7l";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
   Wallet,
   Iban,
   PayPal,
}

impl Kind {
   pub const fn words(self) -> &'static str {
      match self {
         Self::Wallet => "wallet address",
         Self::Iban => "bank account",
         Self::PayPal => "PayPal link",
      }
   }

   pub const fn code(self) -> &'static str {
      match self {
         Self::Wallet => "w",
         Self::Iban => "i",
         Self::PayPal => "p",
      }
   }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Detail {
   pub kind:  Kind,
   pub value: String,
}

impl Detail {
   pub fn hint(&self) -> String {
      let chars = self.value.chars().collect::<Vec<_>>();
      if chars.len() <= 10 {
         return self.value.clone();
      }
      let head = chars[..4].iter().collect::<String>();
      let tail = chars[chars.len() - 4..].iter().collect::<String>();
      format!("{head}\u{2026}{tail}")
   }

   pub fn ends(&self) -> (String, String) {
      let chars = self.value.chars().collect::<Vec<_>>();
      let take = 4.min(chars.len());
      (chars[..take].iter().collect(), chars[chars.len() - take..].iter().collect())
   }

   pub fn fingerprint(&self) -> String {
      format!("{}{:016x}", self.kind.code(), fnv(&self.value))
   }
}

pub fn fnv(text: &str) -> u64 {
   let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
   for byte in text.bytes() {
      hash ^= u64::from(byte);
      hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
   }
   hash
}

fn all_in(token: &str, set: &str) -> bool {
   token.chars().all(|letter| set.contains(letter))
}

fn mixed(token: &str) -> bool {
   token.chars().any(|letter| letter.is_ascii_uppercase())
      && token.chars().any(|letter| letter.is_ascii_lowercase())
      && token.chars().any(|letter| letter.is_ascii_digit())
}

pub fn is_wallet(token: &str) -> bool {
   let length = token.len();
   if let Some(hex) = token.strip_prefix("0x") {
      return hex.len() == 40 && hex.chars().all(|letter| letter.is_ascii_hexdigit());
   }
   for prefix in ["bc1", "ltc1", "tb1"] {
      if let Some(rest) = token.strip_prefix(prefix) {
         return (25..=87).contains(&rest.len()) && all_in(rest, BECH32);
      }
   }
   if !all_in(token, BASE58) || !mixed(token) {
      return false;
   }
   match token.chars().next() {
      Some('1' | '3') => (26..=35).contains(&length),
      Some('L' | 'M') if (26..=34).contains(&length) => true,
      Some('T') if length == 34 => true,
      Some('4' | '8') if length == 95 => true,
      _ => (32..=44).contains(&length),
   }
}

fn iban_ok(iban: &str) -> bool {
   if !(15..=34).contains(&iban.len()) {
      return false;
   }
   let bytes = iban.as_bytes();
   if !(bytes[0].is_ascii_uppercase() && bytes[1].is_ascii_uppercase() && bytes[2].is_ascii_digit() && bytes[3].is_ascii_digit()) {
      return false;
   }
   let moved = format!("{}{}", &iban[4..], &iban[..4]);
   let mut rest: u32 = 0;
   for letter in moved.chars() {
      let value = match letter {
         '0'..='9' => letter as u32 - '0' as u32,
         'A'..='Z' => letter as u32 - 'A' as u32 + 10,
         _ => return false,
      };
      rest = if value >= 10 { (rest * 100 + value) % 97 } else { (rest * 10 + value) % 97 };
   }
   rest == 1
}

pub fn ibans(text: &str) -> Vec<String> {
   let upper = text.to_ascii_uppercase();
   let tokens = upper
      .split(|letter: char| !letter.is_ascii_alphanumeric() && letter != ' ')
      .flat_map(|part| part.split(' '))
      .filter(|token| !token.is_empty())
      .collect::<Vec<_>>();
   let mut found = Vec::new();
   let mut at = 0;
   while at < tokens.len() {
      let first = tokens[at];
      let starts = first.len() >= 4 && first.as_bytes()[..2].iter().all(u8::is_ascii_uppercase) && first.as_bytes()[2..4].iter().all(u8::is_ascii_digit);
      if !starts {
         at += 1;
         continue;
      }
      let mut joined = String::new();
      let mut best = None;
      for (offset, token) in tokens[at..].iter().enumerate() {
         if offset > 0 && token.len() > 4 {
            break;
         }
         joined.push_str(token);
         if joined.len() > 34 {
            break;
         }
         if iban_ok(&joined) {
            best = Some((joined.clone(), offset));
         }
      }
      match best {
         Some((iban, used)) => {
            found.push(iban);
            at += used + 1;
         },
         None => at += 1,
      }
   }
   found
}

fn paypal(text: &str) -> Vec<String> {
   let lower = text.to_ascii_lowercase();
   lower
      .match_indices("paypal.me/")
      .filter_map(|(at, marker)| {
         let name = lower[at + marker.len()..]
            .split(|letter: char| !(letter.is_ascii_alphanumeric() || letter == '_' || letter == '-'))
            .next()?;
         (name.len() >= 2).then(|| format!("paypal.me/{name}"))
      })
      .collect()
}

pub fn details(text: &str) -> Vec<Detail> {
   let mut found = Vec::new();
   for token in text.split(|letter: char| !letter.is_ascii_alphanumeric()) {
      if token.len() >= 26 && is_wallet(token) {
         found.push(Detail {
            kind:  Kind::Wallet,
            value: token.to_owned(),
         });
      }
   }
   for iban in ibans(text) {
      found.push(Detail {
         kind:  Kind::Iban,
         value: iban,
      });
   }
   for link in paypal(text) {
      found.push(Detail {
         kind:  Kind::PayPal,
         value: link,
      });
   }
   found.dedup();
   found
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn finds_payment_details() {
      assert_eq!(ibans("pay DE89 3704 0044 0532 0130 00 thanks"), vec!["DE89370400440532013000".to_owned()]);
      assert!(ibans("DE89 3704 0044 0532 0130 01").is_empty());
      assert!(is_wallet("0x52908400098527886E0F7030069857D2E4169EE7"));
      assert!(is_wallet("bc1qar0srrr7xfkvy5l643lydnw9re59gtzzwf5mdq"));
      assert!(!is_wallet("ThisIsJustAVeryLongWordWithoutDigitsInIt"));
      assert_eq!(details("paypal.me/someone ok").len(), 1);
   }
}
