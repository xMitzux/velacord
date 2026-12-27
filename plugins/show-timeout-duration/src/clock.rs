const MINUTE_MS: u64 = 60_000;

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

fn offset_seconds(zone: &str) -> Option<i64> {
   let (sign, zone) = match zone.split_at_checked(1)? {
      ("Z", "") => return Some(0),
      ("+", zone) => (1, zone),
      ("-", zone) => (-1, zone),
      _ => return None,
   };
   let (hours, minutes) = zone.split_once(':')?;
   Some(sign * (hours.parse::<i64>().ok()? * 3600 + minutes.parse::<i64>().ok()? * 60))
}

pub fn unix_ms(stamp: &str) -> Option<u64> {
   let (date, rest) = stamp.split_once('T')?;
   let mut date = date.splitn(3, '-').map(str::parse::<i64>);
   let (year, month, day) = (
      date.next()?.ok()?,
      date.next()?.ok()?,
      date.next()?.ok()?,
   );
   let zone_at = rest.find(['Z', '+', '-'])?;
   let (time, zone) = rest.split_at(zone_at);
   let whole_seconds = time.split('.').next()?;
   let mut time = whole_seconds.splitn(3, ':').map(str::parse::<i64>);
   let (hour, minute, second) = (
      time.next()?.ok()?,
      time.next()?.ok()?,
      time.next()?.ok()?,
   );
   let seconds = days_since_1970(year, month, day) * 86_400
      + hour * 3600
      + minute * 60
      + second
      - offset_seconds(zone)?;
   u64::try_from(seconds).ok()?.checked_mul(1000)
}

pub fn time_left(until: u64, now: u64) -> Option<String> {
   let left = until.checked_sub(now).filter(|left| *left > 0)?;
   let minutes = left.div_ceil(MINUTE_MS);
   let (days, hours, minutes) = (minutes / 1440, minutes / 60 % 24, minutes % 60);
   Some(match (days, hours, minutes) {
      (0, 0, minutes) => format!("{minutes}m"),
      (0, hours, 0) => format!("{hours}h"),
      (0, hours, minutes) => format!("{hours}h {minutes}m"),
      (days, 0, _) => format!("{days}d"),
      (days, hours, _) => format!("{days}d {hours}h"),
   })
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn stamps_turn_into_milliseconds() {
      assert_eq!(unix_ms("1970-01-01T00:00:00Z"), Some(0));
      assert_eq!(unix_ms("2000-03-01T00:00:00.000000+00:00"), Some(951_868_800_000));
      assert_eq!(unix_ms("2000-02-29T23:30:00-00:30"), Some(951_868_800_000));
      assert_eq!(unix_ms("2024-02-29T12:00:00+02:00"), Some(1_709_200_800_000));
      assert_eq!(unix_ms("soon"), None);
   }

   #[test]
   fn the_two_biggest_units_are_enough() {
      assert_eq!(time_left(1_000, 1_000), None);
      assert_eq!(time_left(1_000, 5_000), None);
      assert_eq!(time_left(1_000, 0).as_deref(), Some("1m"));
      assert_eq!(time_left(135 * MINUTE_MS, 0).as_deref(), Some("2h 15m"));
      assert_eq!(time_left(120 * MINUTE_MS, 0).as_deref(), Some("2h"));
      assert_eq!(time_left(1440 * MINUTE_MS, 0).as_deref(), Some("1d"));
      assert_eq!(time_left(1500 * MINUTE_MS, 0).as_deref(), Some("1d 1h"));
   }
}
