const BREAK_MS: u64 = 15 * 60 * 1000;

pub const KEY: &str = "since";
pub const BEAT_MS: u32 = 60_000;

#[must_use]
pub fn resume(saved: Option<&str>, now: u64) -> u64 {
   saved
      .and_then(read)
      .filter(|&(started, seen)| started <= seen && seen <= now && now - seen < BREAK_MS)
      .map_or(now, |(started, _)| started)
}

#[must_use]
pub fn note(started: u64, now: u64) -> String {
   format!("[{started},{now}]")
}

fn read(saved: &str) -> Option<(u64, u64)> {
   let (started, seen) = saved
      .trim()
      .strip_prefix('[')?
      .strip_suffix(']')?
      .split_once(',')?;
   Some((started.trim().parse().ok()?, seen.trim().parse().ok()?))
}

#[cfg(test)]
mod tests {
   use super::*;

   const HOUR: u64 = 60 * 60 * 1000;

   #[test]
   fn a_restart_goes_on_and_a_long_break_starts_again() {
      let saved = note(HOUR, 3 * HOUR);
      assert_eq!(resume(Some(&saved), 3 * HOUR + 20_000), HOUR);
      assert_eq!(resume(Some(&saved), 3 * HOUR + BREAK_MS - 1), HOUR);
      assert_eq!(
         resume(Some(&saved), 3 * HOUR + BREAK_MS),
         3 * HOUR + BREAK_MS
      );
   }

   #[test]
   fn anything_odd_starts_now() {
      assert_eq!(resume(None, HOUR), HOUR);
      assert_eq!(resume(Some("null"), HOUR), HOUR);
      assert_eq!(resume(Some("[5]"), HOUR), HOUR);
      assert_eq!(resume(Some(&note(HOUR, 2 * HOUR)), HOUR), HOUR);
      assert_eq!(resume(Some(&note(3 * HOUR, HOUR)), HOUR), HOUR);
   }
}
