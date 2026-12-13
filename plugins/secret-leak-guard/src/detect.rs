#[derive(Clone, Copy, Default)]
pub struct Families {
   pub discord:      bool,
   pub developer:    bool,
   pub private_keys: bool,
   pub passwords:    bool,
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
      }
   }
}

const PASSWORD_WORDS: [&str; 4] = ["password", "passwd", "passwort", "passphrase"];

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
      || ![user, stamp, signature].iter().all(|part| is_base64url(part))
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
      && [head, body, signature].iter().all(|part| is_base64url(part))
}

fn rest_after<'a>(piece: &'a str, prefixes: &[&str]) -> Option<&'a str> {
   prefixes.iter().find_map(|prefix| piece.strip_prefix(prefix))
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
      && rest.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
   {
      return Some(Secret::GitHub);
   }
   if let Some(rest) = rest_after(piece, &["xoxa-", "xoxb-", "xoxp-", "xoxr-", "xoxs-"])
      && rest.len() >= 10
      && rest.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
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
      && rest.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
   {
      return Some(Secret::Google);
   }
   piece
      .split(|letter: char| !letter.is_ascii_alphanumeric())
      .any(|word| {
         word.len() == 20
            && (word.starts_with("AKIA") || word.starts_with("ASIA"))
            && word.bytes().all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())
      })
      .then_some(Secret::Aws)
}

fn webhook_in(text: &str) -> bool {
   let lower = text.to_ascii_lowercase();
   ["discord.com/api/", "discordapp.com/api/"].iter().any(|marker| {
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

fn private_key_in(text: &str) -> bool {
   text.match_indices("-----BEGIN ").any(|(at, _)| {
      let window = &text[at..];
      let line = window.split('\n').next().unwrap_or(window);
      line.contains("PRIVATE KEY-----")
   })
}

fn password_in(text: &str) -> bool {
   let lower = text.to_lowercase();
   PASSWORD_WORDS.iter().any(|word| {
      lower.match_indices(word).any(|(at, _)| {
         let before = lower[..at].chars().next_back();
         if before.is_some_and(char::is_alphanumeric) {
            return false;
         }
         let mut rest = lower[at + word.len()..].trim_start_matches([' ', '\t']);
         let Some(after_sign) = rest.strip_prefix(['=', ':']) else {
            return false;
         };
         rest = after_sign.trim_start_matches([' ', '\t', '"', '\'', '`']);
         let value = rest
            .split(|letter: char| letter.is_whitespace() || matches!(letter, '"' | '\'' | '`'))
            .next()
            .unwrap_or_default();
         value.chars().count() >= 4 && !value.chars().all(|letter| matches!(letter, '*' | '.' | '•' | 'x'))
      })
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
   if families.passwords && password_in(text) {
      return Some(Secret::Password);
   }
   None
}
