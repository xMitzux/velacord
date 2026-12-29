use crate::{
   account::{
      email_in,
      paypal_in,
   },
   label::{
      Labelled,
      after_sign,
      clean,
      first_value,
      is_hidden,
      places,
      values,
   },
};

#[derive(Clone, Copy, Default)]
pub struct Families {
   pub discord:      bool,
   pub developer:    bool,
   pub private_keys: bool,
   pub passwords:    bool,
   pub contact:      bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Secret {
   DiscordToken,
   Webhook,
   GitHub,
   Slack,
   Stripe,
   Aws,
   Google,
   Jwt,
   PrivateKey,
   Password,
   Code,
   Recovery,
   Service,
   Labelled,
   Email,
   PayPal,
}

impl Secret {
   pub const fn noun(self) -> &'static str {
      match self {
         Self::DiscordToken => "a Discord token",
         Self::Webhook => "a Discord webhook link",
         Self::GitHub => "a GitHub token",
         Self::Slack => "a Slack token",
         Self::Stripe => "a Stripe secret key",
         Self::Aws => "an AWS access key",
         Self::Google => "a Google API key",
         Self::Jwt => "a login token (JWT)",
         Self::PrivateKey => "a private key",
         Self::Password => "a password",
         Self::Code => "a PIN or security code",
         Self::Recovery => "a recovery code or phrase",
         Self::Service => "a secret key for an online service",
         Self::Labelled => "a token or key",
         Self::Email => "an email address",
         Self::PayPal => "a PayPal account",
      }
   }
}

const SIGNS: [char; 3] = ['=', ':', ';'];
const LONG_PASSWORD_WORDS: [&str; 9] = [
   "password",
   "passwords",
   "passwd",
   "passwrd",
   "passwort",
   "passwörter",
   "passphrase",
   "passcode",
   "kennwort",
];
const SHORT_PASSWORD_WORDS: [&str; 5] = ["pw", "pwd", "pswd", "psw", "pws"];
const CODE_WORDS: [&str; 8] = [
   "pin", "puk", "tan", "2fa", "cvv", "cvc", "2fa code", "2fa-code",
];
const RECOVERY_WORDS: [&str; 11] = [
   "seed phrase",
   "seed-phrase",
   "seedphrase",
   "recovery phrase",
   "recovery code",
   "recovery codes",
   "backup code",
   "backup codes",
   "backup-codes",
   "wiederherstellungscode",
   "wiederherstellungscodes",
];
const KEY_WORDS: [&str; 10] = [
   "token",
   "api key",
   "api-key",
   "api_key",
   "apikey",
   "secret",
   "access key",
   "access_key",
   "authorization",
   "cookie",
];
const LINKING_WORDS: [&str; 7] = ["is", "ist", "lautet", "war", "was", "heißt", "wäre"];
const LONGEST_NOTE: usize = 30;
const SERVICE_STARTS: [&str; 10] = [
   "sk-", "glpat-", "npm_", "hf_", "pypi-", "dop_v1_", "shpat_", "whsec_", "sk_test_", "xapp-",
];

fn is_token_char(letter: char) -> bool {
   letter.is_ascii_alphanumeric() || matches!(letter, '_' | '-' | '.')
}

fn is_base64url(text: &str) -> bool {
   !text.is_empty()
      && text
         .bytes()
         .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'+' | b'/'))
}

fn sextet(byte: u8) -> Option<u32> {
   match byte {
      b'A'..=b'Z' => Some(u32::from(byte - b'A')),
      b'a'..=b'z' => Some(u32::from(byte - b'a') + 26),
      b'0'..=b'9' => Some(u32::from(byte - b'0') + 52),
      b'-' | b'+' => Some(62),
      b'_' | b'/' => Some(63),
      _ => None,
   }
}

fn decode_base64url(text: &str) -> Option<Vec<u8>> {
   let mut out = Vec::with_capacity(text.len() * 3 / 4);
   let mut buffer = 0u32;
   let mut bits = 0u32;
   for byte in text.trim_end_matches('=').bytes() {
      buffer = (buffer << 6) | sextet(byte)?;
      bits += 6;
      if bits >= 8 {
         bits -= 8;
         out.push(u8::try_from((buffer >> bits) & 0xFF).ok()?);
      }
   }
   Some(out)
}

fn is_discord_token(token: &str) -> bool {
   if let Some(rest) = token.strip_prefix("mfa.") {
      return rest.len() >= 80 && is_base64url(rest);
   }
   let parts = token.split('.').collect::<Vec<_>>();
   let [user, stamp, signature] = parts.as_slice() else {
      return false;
   };
   if !(22..=28).contains(&user.len())
      || !(6..=7).contains(&stamp.len())
      || signature.len() < 25
      || ![user, stamp, signature]
         .iter()
         .all(|part| is_base64url(part))
   {
      return false;
   }
   decode_base64url(user).is_some_and(|decoded| {
      (17..=20).contains(&decoded.len()) && decoded.iter().all(u8::is_ascii_digit)
   })
}

fn is_jwt(token: &str) -> bool {
   let parts = token.split('.').collect::<Vec<_>>();
   let [head, body, signature] = parts.as_slice() else {
      return false;
   };
   head.starts_with("eyJ")
      && body.starts_with("eyJ")
      && head.len() >= 10
      && body.len() >= 10
      && signature.len() >= 16
      && [head, body, signature]
         .iter()
         .all(|part| is_base64url(part))
}

fn rest_after<'a>(piece: &'a str, prefixes: &[&str]) -> Option<&'a str> {
   prefixes
      .iter()
      .find_map(|prefix| piece.strip_prefix(prefix))
}

fn developer_secret(piece: &str) -> Option<Secret> {
   let alnum = |text: &str| text.bytes().all(|byte| byte.is_ascii_alphanumeric());
   if let Some(rest) = rest_after(piece, &["ghp_", "gho_", "ghu_", "ghs_", "ghr_"])
      && rest.len() >= 30
      && alnum(rest)
   {
      return Some(Secret::GitHub);
   }
   if let Some(rest) = piece.strip_prefix("github_pat_")
      && rest.len() >= 22
      && rest
         .bytes()
         .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
   {
      return Some(Secret::GitHub);
   }
   if let Some(rest) = rest_after(piece, &["xoxa-", "xoxb-", "xoxp-", "xoxr-", "xoxs-"])
      && rest.len() >= 10
      && rest
         .bytes()
         .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
   {
      return Some(Secret::Slack);
   }
   if let Some(rest) = rest_after(piece, &["sk_live_", "rk_live_"])
      && rest.len() >= 16
      && alnum(rest)
   {
      return Some(Secret::Stripe);
   }
   if let Some(rest) = piece.strip_prefix("AIza")
      && rest.len() == 35
      && rest
         .bytes()
         .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
   {
      return Some(Secret::Google);
   }
   let long = |rest: &str, least: usize| {
      rest.len() >= least
         && has_digit(rest)
         && rest
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
   };
   if SERVICE_STARTS
      .iter()
      .any(|start| piece.strip_prefix(start).is_some_and(|rest| long(rest, 20)))
   {
      return Some(Secret::Service);
   }
   piece
      .split(|letter: char| !letter.is_ascii_alphanumeric())
      .any(|word| {
         word.len() == 20
            && (word.starts_with("AKIA") || word.starts_with("ASIA"))
            && word
               .bytes()
               .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())
      })
      .then_some(Secret::Aws)
}

fn webhook_in(text: &str) -> bool {
   let lower = text.to_ascii_lowercase();
   ["discord.com/api/", "discordapp.com/api/"]
      .iter()
      .any(|marker| {
         lower.match_indices(marker).any(|(at, _)| {
            let mut rest = &lower[at + marker.len()..];
            if let Some(versioned) = rest.strip_prefix('v') {
               let digits = versioned.bytes().take_while(u8::is_ascii_digit).count();
               if digits > 0 && versioned[digits..].starts_with('/') {
                  rest = &versioned[digits + 1..];
               }
            }
            let Some(rest) = rest.strip_prefix("webhooks/") else {
               return false;
            };
            let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
            if !(17..=20).contains(&digits) || !rest[digits..].starts_with('/') {
               return false;
            }
            rest[digits + 1..]
               .bytes()
               .take_while(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
               .count()
               >= 30
         })
      })
}

fn telegram_in(text: &str) -> bool {
   text.split(char::is_whitespace).map(clean).any(|word| {
      word.split_once(':').is_some_and(|(bot, key)| {
         (8..=10).contains(&bot.len())
            && bot.bytes().all(|byte| byte.is_ascii_digit())
            && key.len() == 35
            && is_base64url(key)
      })
   })
}

fn private_key_in(text: &str) -> bool {
   text.match_indices("-----BEGIN ").any(|(at, _)| {
      let window = &text[at..];
      let line = window.split('\n').next().unwrap_or(window);
      line.contains("PRIVATE KEY-----")
   })
}

fn has_digit(value: &str) -> bool {
   value.bytes().any(|byte| byte.is_ascii_digit())
}

fn has_letter(value: &str) -> bool {
   value.chars().any(char::is_alphabetic)
}

fn long_enough(found: &Labelled<'_>, least: usize) -> bool {
   found.value.chars().count() >= least && !is_hidden(found.value)
}

fn told(rest: &str) -> bool {
   if !rest.starts_with(char::is_whitespace) {
      return false;
   }
   let mut words = rest
      .lines()
      .next()
      .unwrap_or_default()
      .split_whitespace()
      .map(clean);
   let mut word = words.next().unwrap_or_default();
   if LINKING_WORDS.contains(&word) {
      word = words.next().unwrap_or_default();
   }
   word.chars().count() >= 5 && has_digit(word) && has_letter(word)
}

fn told_with_note(rest: &str) -> bool {
   let line = rest.lines().next().unwrap_or_default();
   if !line.starts_with([' ', '(']) {
      return false;
   }
   let Some(at) = line.find([':', '=', '.', '?', '!', ',']) else {
      return false;
   };
   if line[..at].chars().count() > LONGEST_NOTE {
      return false;
   }
   after_sign(&line[at..], &[':', '='])
      .map(first_value)
      .is_some_and(|found| long_enough(&found, 4) && has_digit(found.value))
}

fn password_in(lower: &str) -> bool {
   let long = values(lower, &LONG_PASSWORD_WORDS, &SIGNS, true);
   let short = values(lower, &SHORT_PASSWORD_WORDS, &SIGNS, false);
   let pass = values(lower, &["pass"], &[':', '='], false);
   if long.iter().chain(&pass).any(|found| long_enough(found, 4))
      || short.iter().any(|found| long_enough(found, 3))
   {
      return true;
   }
   let mut rests = places(lower, &LONG_PASSWORD_WORDS, true);
   rests.extend(places(lower, &SHORT_PASSWORD_WORDS, false));
   rests
      .into_iter()
      .any(|rest| told(rest) || told_with_note(rest))
}

fn code_in(lower: &str) -> bool {
   values(lower, &CODE_WORDS, &SIGNS, false)
      .iter()
      .any(|found| {
         (3..=10).contains(&found.value.len())
            && found.value.bytes().all(|byte| byte.is_ascii_digit())
      })
}

fn recovery_in(lower: &str) -> bool {
   values(lower, &RECOVERY_WORDS, &SIGNS, false)
      .iter()
      .any(|found| long_enough(found, 3))
}

fn labelled_key_in(lower: &str) -> bool {
   let named = values(lower, &KEY_WORDS, &SIGNS, true);
   let bearer = places(lower, &["bearer "], false)
      .into_iter()
      .map(first_value);
   named.into_iter().chain(bearer).any(|found| {
      found.value.len() >= 12
         && has_digit(found.value)
         && has_letter(found.value)
         && !found.value.starts_with("http")
         && !found.value.starts_with('<')
   })
}

pub fn find_secret(text: &str, families: Families) -> Option<Secret> {
   if families.private_keys && private_key_in(text) {
      return Some(Secret::PrivateKey);
   }
   if families.discord && webhook_in(text) {
      return Some(Secret::Webhook);
   }
   for token in text.split(|letter: char| !is_token_char(letter)) {
      let token = token.trim_matches(['.', '-']);
      if token.len() < 16 {
         continue;
      }
      if families.discord && is_discord_token(token) {
         return Some(Secret::DiscordToken);
      }
      if families.developer {
         if is_jwt(token) {
            return Some(Secret::Jwt);
         }
         if let Some(found) = token.split('.').find_map(developer_secret) {
            return Some(found);
         }
      }
   }
   let lower = text.to_lowercase();
   if families.developer {
      if text.contains("_|WARNING:-DO-NOT-SHARE-THIS") || telegram_in(text) {
         return Some(Secret::Service);
      }
      if labelled_key_in(&lower) {
         return Some(Secret::Labelled);
      }
   }
   if families.passwords {
      if password_in(&lower) {
         return Some(Secret::Password);
      }
      if recovery_in(&lower) {
         return Some(Secret::Recovery);
      }
      if code_in(&lower) {
         return Some(Secret::Code);
      }
   }
   if families.contact {
      if paypal_in(text) {
         return Some(Secret::PayPal);
      }
      if email_in(text) {
         return Some(Secret::Email);
      }
   }
   None
}

#[cfg(test)]
mod tests {
   use super::*;

   const ALL: Families = Families {
      discord:      true,
      developer:    true,
      private_keys: true,
      passwords:    true,
      contact:      true,
   };

   fn all_found(texts: &[&str], secret: Secret) {
      for text in texts {
         assert_eq!(find_secret(text, ALL), Some(secret), "{text}");
      }
   }

   #[test]
   fn finds_passwords_however_they_are_written() {
      all_found(
         &[
            "password=hunter2",
            "passwd: hunter2",
            "Passwort : geheim",
            "pw: hallo",
            "PW=hallo",
            "pw; hallo",
            "pw:hallo",
            "pwd = abc",
            "**pw:** ||hallo||",
            "\"password\": \"hallo\"",
            "user max pass: hallo",
            "DB_PASSWORD=hallo",
            "WLAN-Passwort:\nhallo",
            "mein passwort ist hallo123",
            "my password is hunter2",
            "pw hunter2",
            "pw für netflix: hallo123",
            "pw -> hallo",
         ],
         Secret::Password,
      );
   }

   #[test]
   fn finds_codes_tokens_and_keys() {
      all_found(&["pin: 1234", "TAN=123456", "2fa: 123456"], Secret::Code);
      all_found(
         &["seed phrase: apple tree house", "backup codes: ab12-cd34"],
         Secret::Recovery,
      );
      all_found(
         &[
            "token: a1b2c3d4e5f6g7",
            "access_token=a1b2c3d4e5f6g7",
            "api key: a1b2c3d4e5f6g7",
            "Authorization: Bearer a1b2c3d4e5f6g7",
         ],
         Secret::Labelled,
      );
      all_found(
         &[
            "sk-proj-a1b2c3d4e5f6g7h8i9j0k1",
            "glpat-a1b2c3d4e5f6g7h8i9j0",
            "123456789:AAa1b2c3d4e5f6g7h8i9j0a1b2c3d4e5f6g",
         ],
         Secret::Service,
      );
   }

   #[test]
   fn finds_mail_addresses_and_paypal() {
      all_found(
         &[
            "max@web.de",
            "max.mustermann@firma-xy.de",
            "schreib an (max@gmail.com), danke",
            "email:max",
            "E-Mail= maxmuster",
            "email; max",
            "mail: max@irgendwas.org",
            "einfach vorname und dann @web.de",
            "max @ gmail.com",
            "max (at) web (dot) de",
            "max[at]gmx.net",
         ],
         Secret::Email,
      );
      all_found(
         &[
            "PP: maxmuster",
            "pp= max@web.de",
            "PayPal: max mustermann",
            "paypal; max",
            "https://paypal.me/max",
            "paypal.com/paypalme/max",
         ],
         Secret::PayPal,
      );
   }

   #[test]
   fn leaves_everyday_messages_alone() {
      for text in [
         "i forgot my password",
         "passwort vergessen?",
         "Passwort: ****",
         "pw: ?",
         "what is the pw?",
         "i'll pass; thanks",
         "pass mal auf: heute 18 uhr",
         "spiel mit 300pp: krass",
         "pp: ja",
         "pp: https://example.com/bild1.png",
         "mit paypal zahlen geht auch",
         "schick mir ne email",
         "email?",
         "@max.mueller schau mal",
         "<@123456789012345678> hi",
         "https://medium.com/@max.mueller/text",
         "git@github.com:velacord/velacord.git",
         "npm i react@18.2.0",
         "pin the message: it is important",
         "tan(45) = 1",
         "token: 123456789012345678",
         "my secret: i like cats",
         "der token: geht nicht mehr",
         "sk-learn ist super",
         "wir sehen uns um 12:30",
         "ping: 35",
      ] {
         assert_eq!(find_secret(text, ALL), None, "{text}");
      }
   }
}
