fn days_since_1970(year: i64, month: i64, day: i64) -> i64 {
   let (year, month) = if month > 2 {
      (year, month - 3)
   } else {
      (year - 1, month + 9)
   };
   let leap_days = year.div_euclid(4) - year.div_euclid(100) + year.div_euclid(400);
   let day_of_year = (153 * month + 2) / 5 + day - 1;
   365 * year + leap_days + day_of_year - 719_468
}

fn three_numbers(text: &str, mark: char) -> Option<(i64, i64, i64)> {
   let mut parts = text.splitn(3, mark).map(str::parse::<i64>);
   Some((
      parts.next()?.ok()?,
      parts.next()?.ok()?,
      parts.next()?.ok()?,
   ))
}

pub fn unix_ms(stamp: &str) -> Option<u64> {
   let (date, rest) = stamp.split_once('T')?;
   let (time, zone) = rest.split_at(rest.find(['Z', '+', '-', '.']).unwrap_or(rest.len()));
   let zone = zone.trim_start_matches(|letter: char| letter == '.' || letter.is_ascii_digit());
   if !matches!(zone, "" | "Z" | "+00:00") {
      return None;
   }
   let (year, month, day) = three_numbers(date, '-')?;
   let (hour, minute, second) = three_numbers(time, ':')?;
   let seconds = days_since_1970(year, month, day) * 86_400 + hour * 3600 + minute * 60 + second;
   u64::try_from(seconds).ok()?.checked_mul(1000)
}

fn counted(count: u64, unit: &str) -> String {
   let plural = if count == 1 { "" } else { "s" };
   format!("{count} {unit}{plural} ago")
}

pub fn ago(then: u64, now: u64) -> String {
   let minutes = now.saturating_sub(then) / 60_000;
   match minutes {
      0..=1 => "just now".to_owned(),
      2..=59 => counted(minutes, "minute"),
      60..=1439 => counted(minutes / 60, "hour"),
      _ => counted(minutes / 1440, "day"),
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn stamps_turn_into_milliseconds() {
      assert_eq!(unix_ms("1970-01-02T00:00:01Z"), Some(86_401_000));
      assert_eq!(
         unix_ms("2000-03-01T00:00:00.250000+00:00"),
         Some(951_868_800_000)
      );
      assert_eq!(unix_ms("2000-03-01T00:00:00"), Some(951_868_800_000));
      assert_eq!(unix_ms("2000-03-01T00:00:00+05:00"), None);
      assert_eq!(unix_ms("yesterday"), None);
   }

   #[test]
   fn says_how_long_ago() {
      assert_eq!(ago(0, 90_000), "just now");
      assert_eq!(ago(0, 5 * 60_000), "5 minutes ago");
      assert_eq!(ago(0, 60 * 60_000), "1 hour ago");
      assert_eq!(ago(0, 49 * 60 * 60_000), "2 days ago");
      assert_eq!(ago(60_000, 0), "just now");
   }
}
