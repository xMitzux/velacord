const MONTH_STARTS: [i64; 12] = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334];
const DAYS_BEFORE_1970: i64 = 719_162;

fn numbers<const COUNT: usize>(text: &str, between: char) -> Option<[i64; COUNT]> {
   let mut found = [0; COUNT];
   let mut parts = text.split(between);
   for place in &mut found {
      let part = parts
         .next()
         .filter(|part| part.bytes().all(|byte| byte.is_ascii_digit()))?;
      *place = part.parse().ok()?;
   }
   parts.next().is_none().then_some(found)
}

fn days_since_1970(year: i64, month: i64, day: i64) -> Option<i64> {
   let start = MONTH_STARTS.get(usize::try_from(month - 1).ok()?)?;
   if !(1..=9999).contains(&year) || !(1..=31).contains(&day) {
      return None;
   }
   let before = year - 1;
   let leap_days = before / 4 - before / 100 + before / 400;
   let leap_year = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
   let leap_day = i64::from(leap_year && month > 2);
   Some(before * 365 + leap_days + start + leap_day + day - 1 - DAYS_BEFORE_1970)
}

fn offset_minutes(zone: &str) -> Option<i64> {
   if zone.eq_ignore_ascii_case("z") || zone.is_empty() {
      return Some(0);
   }
   let sign = if zone.starts_with('-') { -1 } else { 1 };
   let [hours, minutes] = numbers(&zone[1..], ':')?;
   Some(sign * (hours * 60 + minutes))
}

pub fn read_time(text: &str) -> Option<i64> {
   let (date, rest) = text.trim().split_once(['T', 't'])?;
   let zone_at = rest.find(['Z', 'z', '+', '-']).unwrap_or(rest.len());
   let (time, zone) = rest.split_at(zone_at);
   let (time, fraction) = time.split_once('.').unwrap_or((time, ""));
   if !fraction.bytes().all(|byte| byte.is_ascii_digit()) {
      return None;
   }
   let [year, month, day] = numbers(date, '-')?;
   let [hours, minutes, seconds] = numbers(time, ':')?;
   let millis = fraction
      .bytes()
      .chain(std::iter::repeat(b'0'))
      .take(3)
      .fold(0, |millis, digit| millis * 10 + i64::from(digit - b'0'));
   let of_day = hours * 60 + minutes - offset_minutes(zone)?;
   Some((days_since_1970(year, month, day)? * 1440 + of_day) * 60_000 + seconds * 1000 + millis)
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn times_from_discord_are_read() {
      let time = 1_798_293_909_123;
      assert_eq!(read_time("2026-12-26T14:05:09.123000+00:00"), Some(time));
      assert_eq!(read_time("2026-12-26T14:05:09.123Z"), Some(time));
      assert_eq!(read_time("2026-12-26T14:05:09"), Some(time - 123));
      assert_eq!(read_time("2026-12-26T14:05:09.1Z"), Some(time - 23));
      assert_eq!(read_time("1970-01-01T00:00:00Z"), Some(0));
      assert_eq!(read_time("2024-02-29T12:00:00Z"), Some(1_709_208_000_000));
      assert_eq!(read_time("2024-03-01T00:00:00Z"), Some(1_709_251_200_000));
   }

   #[test]
   fn other_zones_count() {
      let utc = read_time("2026-01-01T00:30:00Z");
      assert_eq!(read_time("2026-01-01T02:00:00+01:30"), utc);
      assert_eq!(read_time("2025-12-31T19:30:00-05:00"), utc);
   }

   #[test]
   fn old_times_are_before_zero() {
      assert_eq!(read_time("1969-12-31T23:59:59Z"), Some(-1000));
      assert!(read_time("0001-01-01T00:00:00Z").is_some_and(|time| time < 0));
   }

   #[test]
   fn anything_else_is_no_time() {
      for text in [
         "",
         "null",
         "2026-12-26",
         "2026-13-01T00:00:00Z",
         "2026-00-01T00:00:00Z",
         "2026-01-00T00:00:00Z",
         "2026-01-01T00:00Z",
         "2026-01-01T00:00:00+1",
         "2026-01-01T00:00:00.x1Z",
         "-1-01-01T00:00:00Z",
         "2026-01-01Té",
         "99999999999999999999-01-01T00:00:00Z",
      ] {
         assert_eq!(read_time(text), None, "{text}");
      }
   }
}
