use std::{
   cell::RefCell,
   collections::hash_map::DefaultHasher,
   hash::{
      Hash,
      Hasher,
   },
};

use exports::velacord::plugin::composer_handler::PasteVerdict;
use velacord::plugin::{
   composer::{
      PasteHook,
      hook_paste,
   },
   host::now,
   log::{
      Level,
      write,
   },
   types::Place,
   ui::toast,
};

const CONFIRM_MS: u64 = 15_000;

#[derive(Clone, velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "tokens",
      title = "Login tokens",
      description = "Discord tokens and other login tokens that let someone into an account",
      default = true
   )]
   tokens:   bool,
   #[setting(
      key = "keys",
      title = "Private and API keys",
      description = "Private key blocks and keys for services like GitHub, AWS, Stripe, Slack or Google",
      default = true
   )]
   keys:     bool,
   #[setting(
      key = "webhooks",
      title = "Webhook links",
      description = "A Discord webhook link lets anyone post into that channel",
      default = true
   )]
   webhooks: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Secret {
   DiscordToken,
   LoginToken,
   PrivateKey,
   ServiceKey,
   Webhook,
}

impl Secret {
   const fn words(self) -> &'static str {
      match self {
         Self::DiscordToken => "a Discord login token",
         Self::LoginToken => "a login token",
         Self::PrivateKey => "a private key",
         Self::ServiceKey => "a secret service key",
         Self::Webhook => "a webhook link",
      }
   }

   const fn wanted(self, options: &Options) -> bool {
      match self {
         Self::DiscordToken | Self::LoginToken => options.tokens,
         Self::PrivateKey | Self::ServiceKey => options.keys,
         Self::Webhook => options.webhooks,
      }
   }
}

thread_local! {
   static OPTIONS: RefCell<Option<Options>> = const { RefCell::new(None) };
   static HOOK: RefCell<Option<PasteHook>> = const { RefCell::new(None) };
   static HELD: RefCell<Option<(u64, u64)>> = const { RefCell::new(None) };
}

fn options() -> Options {
   OPTIONS.with_borrow_mut(|cached| cached.get_or_insert_with(Options::load).clone())
}

fn fingerprint(text: &str) -> u64 {
   let mut hasher = DefaultHasher::new();
   text.hash(&mut hasher);
   hasher.finish()
}

const fn url_safe(byte: u8) -> bool {
   byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_'
}

fn all_url_safe(part: &str) -> bool {
   !part.is_empty() && part.bytes().all(url_safe)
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

fn decode_base64(text: &str) -> Option<Vec<u8>> {
   let mut out = Vec::with_capacity(text.len() * 3 / 4);
   let mut buffer = 0_u32;
   let mut bits = 0_u32;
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

fn discord_token(word: &str) -> bool {
   let parts = word.split('.').collect::<Vec<_>>();
   let [user, stamp, signature] = parts.as_slice() else {
      return false;
   };
   if !(all_url_safe(user) && all_url_safe(stamp) && all_url_safe(signature)) {
      return false;
   }
   if !(16..=32).contains(&user.len()) || !(5..=8).contains(&stamp.len()) || signature.len() < 25 {
      return false;
   }
   decode_base64(user).is_some_and(|id| (17..=20).contains(&id.len()) && id.iter().all(u8::is_ascii_digit))
}

fn legacy_token(word: &str) -> bool {
   word
      .strip_prefix("mfa.")
      .is_some_and(|rest| rest.len() >= 80 && all_url_safe(rest))
}

fn json_web_token(word: &str) -> bool {
   let parts = word.split('.').collect::<Vec<_>>();
   let [head, body, signature] = parts.as_slice() else {
      return false;
   };
   head.starts_with("eyJ")
      && body.starts_with("eyJ")
      && head.len() >= 10
      && body.len() >= 10
      && signature.len() >= 20
      && [head, body, signature].iter().all(|part| all_url_safe(part))
}

fn tail_is(rest: &str, least: usize, allowed: fn(u8) -> bool) -> bool {
   rest.len() >= least && rest.bytes().all(allowed)
}

const fn alphanumeric(byte: u8) -> bool {
   byte.is_ascii_alphanumeric()
}

const fn upper_or_digit(byte: u8) -> bool {
   byte.is_ascii_uppercase() || byte.is_ascii_digit()
}

const fn token_char(byte: u8) -> bool {
   byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_'
}

fn service_key(word: &str) -> bool {
   for prefix in ["ghp_", "gho_", "ghu_", "ghs_", "ghr_"] {
      if let Some(rest) = word.strip_prefix(prefix) {
         return tail_is(rest, 36, alphanumeric);
      }
   }
   if let Some(rest) = word.strip_prefix("github_pat_") {
      return tail_is(rest, 60, token_char);
   }
   for prefix in ["AKIA", "ASIA"] {
      if let Some(rest) = word.strip_prefix(prefix) {
         return rest.len() == 16 && rest.bytes().all(upper_or_digit);
      }
   }
   for prefix in ["xoxb-", "xoxp-", "xoxa-", "xoxr-", "xoxs-"] {
      if let Some(rest) = word.strip_prefix(prefix) {
         return tail_is(rest, 20, token_char);
      }
   }
   for prefix in ["sk_live_", "rk_live_"] {
      if let Some(rest) = word.strip_prefix(prefix) {
         return tail_is(rest, 20, alphanumeric);
      }
   }
   if let Some(rest) = word.strip_prefix("AIza") {
      return rest.len() == 35 && rest.bytes().all(token_char);
   }
   if let Some(rest) = word.strip_prefix("sk-") {
      return tail_is(rest, 32, token_char) && rest.bytes().any(|byte| byte.is_ascii_digit());
   }
   false
}

fn webhook(text: &str) -> bool {
   let lower = text.to_ascii_lowercase();
   lower.match_indices("/api/webhooks/").any(|(at, found)| {
      let rest = &lower[at + found.len()..];
      let mut parts = rest.splitn(3, '/');
      let id = parts.next().unwrap_or_default();
      let token = parts
         .next()
         .unwrap_or_default()
         .split(|letter: char| !(letter.is_ascii_alphanumeric() || letter == '-' || letter == '_'))
         .next()
         .unwrap_or_default();
      id.len() >= 17 && id.bytes().all(|byte| byte.is_ascii_digit()) && token.len() >= 40
   }) && (lower.contains("discord.com") || lower.contains("discordapp.com"))
}

fn private_key(text: &str) -> bool {
   text.contains("-----BEGIN") && text.contains("PRIVATE KEY-----")
}

fn scan(text: &str) -> Vec<Secret> {
   let mut found = Vec::new();
   let mut note = |secret: Secret| {
      if !found.contains(&secret) {
         found.push(secret);
      }
   };
   if private_key(text) {
      note(Secret::PrivateKey);
   }
   if webhook(text) {
      note(Secret::Webhook);
   }
   let words = text.split(|letter: char| !(letter.is_ascii_alphanumeric() || "-_.".contains(letter)));
   for word in words {
      let word = word.trim_matches('.');
      if word.len() < 20 {
         continue;
      }
      if discord_token(word) || legacy_token(word) {
         note(Secret::DiscordToken);
      } else if json_web_token(word) {
         note(Secret::LoginToken);
      } else if service_key(word) {
         note(Secret::ServiceKey);
      }
   }
   found
}

fn confirmed(print: u64, at: u64) -> bool {
   HELD.with_borrow_mut(|held| {
      let again = held.is_some_and(|(last, when)| last == print && at.saturating_sub(when) <= CONFIRM_MS);
      if again {
         *held = None;
      }
      again
   })
}

struct PasteGuard;

#[velacord_sdk::plugin(
   platform: "desktop",
   grants: [messages],
   settings: Options,
   description: "Stops you from pasting a login token, private key or webhook link into a chat by accident",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for PasteGuard {
   async fn init() -> Result<(), String> {
      match hook_paste(0) {
         Ok(hook) => HOOK.set(Some(hook)),
         Err(err) => write(Level::Info, &format!("paste-guard: no paste hook in this build: {}", err.name())),
      }
      Ok(())
   }

   fn composer_paste(_tag: u32, text: String, _place: Place) -> PasteVerdict {
      let options = options();
      let found = scan(&text)
         .into_iter()
         .filter(|secret| secret.wanted(&options))
         .collect::<Vec<_>>();
      let Some(first) = found.first() else {
         return PasteVerdict::Keep;
      };
      let print = fingerprint(&text);
      let at = now();
      if confirmed(print, at) {
         toast("Pasted anyway");
         return PasteVerdict::Keep;
      }
      HELD.set(Some((print, at)));
      toast(&format!(
         "Paste stopped: that looks like {}. Paste again within 15 seconds to paste it anyway",
         first.words()
      ));
      PasteVerdict::Drop
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      OPTIONS.set(Some(options));
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn finds_a_discord_token() {
      let token = "MTIzNDU2Nzg5MDEyMzQ1Njc4.GabcdE.abcdefghijklmnopqrstuvwxyz0123456789AB";
      assert_eq!(scan(&format!("my token {token} ok")), vec![Secret::DiscordToken]);
   }

   #[test]
   fn leaves_normal_text_alone() {
      assert!(scan("see https://example.com/some/long-path_with.dots-and_more ok").is_empty());
      assert!(scan("version 1.2.3 and file name.tar.gz").is_empty());
      assert!(scan("sk-learn is a library, sk-this-is-not-a-key-at-all-just-words").is_empty());
   }

   #[test]
   fn finds_keys_and_webhooks() {
      assert_eq!(scan("AKIAABCDEFGHIJKLMNOP"), vec![Secret::ServiceKey]);
      assert_eq!(scan("-----BEGIN OPENSSH PRIVATE KEY-----\nabc"), vec![Secret::PrivateKey]);
      let hook = "https://discord.com/api/webhooks/123456789012345678/abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ012345";
      assert_eq!(scan(hook), vec![Secret::Webhook]);
   }
}
