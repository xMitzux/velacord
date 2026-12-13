use std::sync::LazyLock;

use super::pattern::Pattern;

static TOKEN: LazyLock<Pattern> = LazyLock::new(|| {
   Pattern::new(r"\b([A-Za-z0-9_-]{17,40})\.([A-Za-z0-9_-]{5,10})\.([A-Za-z0-9_-]{20,})\b")
});
static MFA_TOKEN: LazyLock<Pattern> =
   LazyLock::new(|| Pattern::new(r"\bmfa\.[A-Za-z0-9_-]{20,}\b"));

fn sextet(byte: u8) -> Option<u32> {
   match byte {
      b'A'..=b'Z' => Some(u32::from(byte - b'A')),
      b'a'..=b'z' => Some(u32::from(byte - b'a') + 26),
      b'0'..=b'9' => Some(u32::from(byte - b'0') + 52),
      b'+' | b'-' => Some(62),
      b'/' | b'_' => Some(63),
      _ => None,
   }
}

pub fn base64url_to_text(part: &str) -> Option<String> {
   let part = part.trim_end_matches('=');
   if part.len() % 4 == 1 {
      return None;
   }
   let mut out = String::new();
   let mut buffer = 0u32;
   let mut bits = 0;
   for byte in part.bytes() {
      buffer = (buffer << 6) | sextet(byte)?;
      bits += 6;
      if bits >= 8 {
         bits -= 8;
         out.push(char::from(((buffer >> bits) & 0xFF) as u8));
      }
   }
   Some(out)
}

pub fn contains_own_token(text: &str, user_id: &str) -> bool {
   if text.is_empty() || user_id.is_empty() {
      return false;
   }
   if TOKEN
      .all(text, 1)
      .into_iter()
      .any(|first| base64url_to_text(first).as_deref() == Some(user_id))
   {
      return true;
   }
   MFA_TOKEN.test(text) && text.contains(user_id)
}
