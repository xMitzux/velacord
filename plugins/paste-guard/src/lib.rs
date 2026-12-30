use std::{
   collections::hash_map::DefaultHasher,
   hash::{
      Hash,
      Hasher,
   },
};

use velacord_sdk::{
   Hold,
   Spot,
   Verdict,
   app,
   coding,
   screen,
   typing::{
      self,
      Moment,
   },
};

const CONFIRM_MS: u64 = 15_000;

velacord_sdk::options! {
   tokens = switch(on),
      "Login tokens",
      "Discord tokens and other login tokens that let someone into an account";

   keys = switch(on),
      "Private and API keys",
      "Private key blocks and keys for services like GitHub, AWS, Stripe, Slack or Google";

   webhooks = switch(on),
      "Webhook links",
      "A Discord webhook link lets anyone post into that channel";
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
   const fn about(self, options: &Options) -> (bool, &'static str) {
      match self {
         Self::DiscordToken => (options.tokens, "a Discord login token"),
         Self::LoginToken => (options.tokens, "a login token"),
         Self::PrivateKey => (options.keys, "a private key"),
         Self::ServiceKey => (options.keys, "a secret service key"),
         Self::Webhook => (options.webhooks, "a webhook link"),
      }
   }
}

velacord_sdk::memory! {
   OPTIONS: Option<Options>;
   HELD: Option<(u64, u64)>;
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
   coding::from_base64(user)
      .is_some_and(|id| (17..=20).contains(&id.len()) && id.iter().all(u8::is_ascii_digit))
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
      && [head, body, signature]
         .iter()
         .all(|part| all_url_safe(part))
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
   let words =
      text.split(|letter: char| !(letter.is_ascii_alphanumeric() || "-_.".contains(letter)));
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
      let again =
         held.is_some_and(|(last, when)| last == print && at.saturating_sub(when) <= CONFIRM_MS);
      if again {
         *held = None;
      }
      again
   })
}

struct PasteGuard;

#[velacord_sdk::plugin(
   platform: "desktop",
   options: Options,
   description: "Stops you from pasting a login token, private key or webhook link into a chat by accident",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for PasteGuard {
   async fn start() -> Result<(), String> {
      typing::follow(0u32, Moment::Paste).offer("pasting can't be followed here");
      Ok(())
   }

   fn before_paste(_tag: u32, text: String, _place: Spot) -> Verdict {
      let options = options();
      let found = scan(&text);
      let mut stopped = found.into_iter().map(|secret| secret.about(&options));
      let Some((_, words)) = stopped.find(|(wanted, _)| *wanted) else {
         return Verdict::Keep;
      };
      let print = fingerprint(&text);
      let at = app::clock();
      if confirmed(print, at) {
         screen::toast("Pasted anyway");
         return Verdict::Keep;
      }
      HELD.set(Some((print, at)));
      screen::toast(&format!(
         "Paste stopped: that looks like {words}. Paste again within 15 seconds to paste it anyway"
      ));
      Verdict::Drop
   }

   async fn changed(_key: OptionsKey, options: Options) {
      OPTIONS.set(Some(options));
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn finds_a_discord_token() {
      let token = "MTIzNDU2Nzg5MDEyMzQ1Njc4.GabcdE.abcdefghijklmnopqrstuvwxyz0123456789AB";
      assert_eq!(scan(&format!("my token {token} ok")), vec![
         Secret::DiscordToken
      ]);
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
      assert_eq!(scan("-----BEGIN OPENSSH PRIVATE KEY-----\nabc"), vec![
         Secret::PrivateKey
      ]);
      let hook = "https://discord.com/api/webhooks/123456789012345678/abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ012345";
      assert_eq!(scan(hook), vec![Secret::Webhook]);
   }
}
