use std::sync::LazyLock;

use velacord_sdk::coding;

use super::pattern::Pattern;

static TOKEN: LazyLock<Pattern> = LazyLock::new(|| {
   Pattern::new(r"\b([A-Za-z0-9_-]{17,40})\.([A-Za-z0-9_-]{5,10})\.([A-Za-z0-9_-]{20,})\b")
});
static MFA_TOKEN: LazyLock<Pattern> =
   LazyLock::new(|| Pattern::new(r"\bmfa\.[A-Za-z0-9_-]{20,}\b"));

pub fn base64url_to_text(part: &str) -> Option<String> {
   let bytes = coding::from_base64(part)?;
   Some(bytes.into_iter().map(char::from).collect())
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
