use std::{
   sync::{
      Mutex,
      MutexGuard,
      PoisonError,
   },
   time::{
      Duration,
      SystemTime,
   },
};

pub fn held<T: ?Sized>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
   mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[must_use]
pub(crate) fn until<'a>(text: &'a str, signs: &[char]) -> &'a str {
   &text[..text.find(signs).unwrap_or(text.len())]
}

#[must_use]
pub fn hex(bytes: &[u8]) -> String {
   let digit = |half: u8| char::from(b"0123456789abcdef"[usize::from(half)]);
   let digits = bytes
      .iter()
      .flat_map(|byte| [digit(byte >> 4), digit(byte & 15)]);
   digits.collect()
}

#[must_use]
pub fn unix_time() -> Duration {
   let since = SystemTime::UNIX_EPOCH.elapsed();
   since.unwrap_or_default()
}

#[must_use]
pub fn millis(time: Duration) -> u64 {
   time.as_millis().try_into().unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
   use super::until;

   #[test]
   fn a_text_ends_at_the_first_sign() {
      for (text, start) in [
         ("a/b?c#d", "a/b"),
         ("a#b?c", "a"),
         ("?", ""),
         ("ü", "ü"),
         ("", ""),
      ] {
         assert_eq!(until(text, &['?', '#']), start);
      }
   }
}
