use std::ops::RangeInclusive;

use crate::{
   app,
   wording,
};

pub const SECOND: u64 = 1000;
pub const MINUTE: u64 = 60 * SECOND;
pub const HOUR: u64 = 60 * MINUTE;
pub const DAY: u64 = 24 * HOUR;

pub const MONTHS: [&str; 12] = [
   "January",
   "February",
   "March",
   "April",
   "May",
   "June",
   "July",
   "August",
   "September",
   "October",
   "November",
   "December",
];
pub const WEEKDAYS: [&str; 7] = [
   "Monday",
   "Tuesday",
   "Wednesday",
   "Thursday",
   "Friday",
   "Saturday",
   "Sunday",
];

const LOWEST_ID: u64 = 1_420_070_400_000;

const STEPS: [(u64, u64, [&str; 2]); 6] = [
   (MINUTE, SECOND, ["second", "seconds"]),
   (HOUR, MINUTE, ["minute", "minutes"]),
   (2 * DAY, HOUR, ["hour", "hours"]),
   (60 * DAY, DAY, ["day", "days"]),
   (730 * DAY, 30 * DAY, ["month", "months"]),
   (u64::MAX, 365 * DAY, ["year", "years"]),
];

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct Date {
   pub year:  i64,
   pub month: i64,
   pub day:   i64,
}

impl Date {
   #[must_use]
   pub const fn new(year: i64, month: i64, day: i64) -> Self {
      Self { year, month, day }
   }

   #[must_use]
   pub fn of(number: i64) -> Self {
      let mut year = 1970 + number.saturating_mul(400).div_euclid(146_097);
      while first_day(year) > number {
         year -= 1;
      }
      while first_day(year + 1) <= number {
         year += 1;
      }
      let mut day = number - first_day(year) + 1;
      let mut month = 1;
      while day > days_in(year, month) {
         day -= days_in(year, month);
         month += 1;
      }
      Self { year, month, day }
   }

   #[must_use]
   pub fn exists(self) -> bool {
      (1..=12).contains(&self.month) && (1..=days_in(self.year, self.month)).contains(&self.day)
   }

   #[must_use]
   pub fn number(self) -> i64 {
      let months = (1..self.month).map(|month| days_in(self.year, month));
      first_day(self.year) + months.sum::<i64>() + self.day - 1
   }

   #[must_use]
   pub fn in_year(self, year: i64) -> Self {
      let day = self.day.min(days_in(year, self.month));
      Self { year, day, ..self }
   }

   #[must_use]
   pub fn again(self, today: i64) -> Self {
      let year = Self::of(today).year;
      let this = self.in_year(year);
      if this.number() < today {
         self.in_year(year + 1)
      } else {
         this
      }
   }

   #[must_use]
   pub fn month_name(self) -> &'static str {
      usize::try_from(self.month - 1)
         .ok()
         .and_then(|place| MONTHS.get(place))
         .copied()
         .unwrap_or_default()
   }

   #[must_use]
   pub fn long(self) -> String {
      format!("{} {} {}", self.day, self.month_name(), self.year)
   }

   #[must_use]
   pub fn short(self) -> String {
      let name = self.month_name();
      format!(
         "{} {} {}",
         self.day,
         name.get(..3).unwrap_or(name),
         self.year
      )
   }

   #[must_use]
   pub fn iso(self) -> String {
      format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
   }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct Moment(i64);

impl Moment {
   #[must_use]
   pub fn here(at: u64) -> Self {
      Self::at(at, app::utc_offset(at).unwrap_or(0))
   }

   #[must_use]
   pub fn utc(at: u64) -> Self {
      Self::at(at, 0)
   }

   #[must_use]
   pub fn at(at: u64, offset_seconds: i32) -> Self {
      Self(
         i64::try_from(at)
            .unwrap_or(i64::MAX)
            .saturating_add(i64::from(offset_seconds) * 1000),
      )
   }

   #[must_use]
   pub const fn wall(ms: i64) -> Self {
      Self(ms)
   }

   #[must_use]
   pub const fn day(self) -> i64 {
      self.0.div_euclid(DAY.cast_signed())
   }

   #[must_use]
   pub const fn into_day(self) -> u64 {
      self.0.rem_euclid(DAY.cast_signed()).cast_unsigned()
   }

   #[must_use]
   pub const fn hour(self) -> usize {
      (self.into_day() / HOUR) as usize
   }

   #[must_use]
   pub const fn minute_of_day(self) -> i64 {
      (self.into_day() / MINUTE).cast_signed()
   }

   #[must_use]
   pub const fn weekday(self) -> usize {
      (self.day() + 3).rem_euclid(7) as usize
   }

   #[must_use]
   pub fn date(self) -> Date {
      Date::of(self.day())
   }

   #[must_use]
   pub fn time(self) -> String {
      let minutes = self.into_day() / MINUTE;
      format!("{:02}:{:02}", minutes / 60, minutes % 60)
   }

   #[must_use]
   pub fn seconds(self) -> String {
      format!("{}:{:02}", self.time(), self.into_day() / SECOND % 60)
   }
}

const fn first_day(year: i64) -> i64 {
   let before = year - 1;
   before * 365 + before.div_euclid(4) - before.div_euclid(100) + before.div_euclid(400) - 719_162
}

#[must_use]
pub const fn days_in(year: i64, month: i64) -> i64 {
   match month {
      2 => first_day(year + 1) - first_day(year) - 337,
      4 | 6 | 9 | 11 => 30,
      _ => 31,
   }
}

#[must_use]
pub const fn made(id: u64) -> u64 {
   (id >> 22) + LOWEST_ID
}

#[must_use]
pub const fn first_id(at: u64) -> u64 {
   at.saturating_sub(LOWEST_ID) << 22
}

#[must_use]
pub fn day(at: u64) -> i64 {
   Moment::here(at).day()
}

#[must_use]
pub fn today() -> i64 {
   day(app::clock())
}

#[must_use]
pub fn time(at: u64) -> String {
   Moment::here(at).time()
}

#[must_use]
pub fn seconds(at: u64) -> String {
   Moment::here(at).seconds()
}

#[must_use]
pub fn long_date(at: u64) -> String {
   Moment::here(at).date().long()
}

#[must_use]
pub fn short_date(at: u64) -> String {
   Moment::here(at).date().short()
}

#[must_use]
pub fn long_stamp(at: u64) -> String {
   stamp(at, None, Date::long)
}

#[must_use]
pub fn short_stamp(at: u64) -> String {
   stamp(at, None, Date::short)
}

#[must_use]
pub fn long_recent(at: u64) -> String {
   stamp(at, Some(today()), Date::long)
}

#[must_use]
pub fn short_recent(at: u64) -> String {
   stamp(at, Some(today()), Date::short)
}

#[must_use]
pub fn short_ago(at: u64) -> String {
   let gone = app::clock().saturating_sub(at);
   if gone < MINUTE {
      "just now".to_owned()
   } else if gone < HOUR {
      format!("{} min ago", gone / MINUTE)
   } else if gone < DAY {
      format!("{} h ago", gone / HOUR)
   } else {
      short_recent(at)
   }
}

fn stamp(at: u64, today: Option<i64>, written: fn(Date) -> String) -> String {
   let moment = Moment::here(at);
   let day = if today == Some(moment.day()) {
      "Today".to_owned()
   } else {
      written(moment.date())
   };
   format!("{day}, {}", moment.time())
}

#[must_use]
pub fn span(ms: u64) -> String {
   let [days, hours, minutes] = [DAY, HOUR, MINUTE].map(|unit| ms / unit);
   match (days, hours, minutes) {
      (0, 0, 0) => format!("{} s", ms / SECOND),
      (0, 0, _) => format!("{minutes} min"),
      (0, ..) => format!("{hours} h {} min", minutes % 60),
      _ => format!("{days} d {} h", hours % 24),
   }
}

#[must_use]
pub fn words(ms: u64) -> String {
   let [.., longest] = STEPS;
   let (_, unit, [one, many]) = STEPS
      .into_iter()
      .find(|(end, ..)| ms < *end)
      .unwrap_or(longest);
   wording::count(usize::try_from(ms / unit).unwrap_or(usize::MAX), one, many)
}

#[must_use]
pub fn read(text: &str) -> Option<u64> {
   read_signed(text).and_then(|ms| u64::try_from(ms).ok())
}

#[must_use]
pub fn read_signed(text: &str) -> Option<i64> {
   let mut left = Reader(text.trim().as_bytes());
   let date = Date::new(
      left.digits(4)?,
      left.after(b"-", 2, 1..=12)?,
      left.after(b"-", 2, 1..=31)?,
   );
   let hours = left.after(b"Tt ", 2, 0..=24)?;
   let minutes = left.after(b":", 2, 0..=59)?;
   let seconds = left.after(b":", 2, 0..=60)?;
   let millis = left.fraction()?;
   let ahead = left.zone()?;
   let known = date.exists() && left.0.is_empty();
   let minutes = (date.number() * 24 + hours) * 60 + minutes - ahead;
   known.then_some((minutes * 60 + seconds) * 1000 + millis)
}

struct Reader<'text>(&'text [u8]);

impl Reader<'_> {
   fn digits(&mut self, places: usize) -> Option<i64> {
      let (number, left) = self.0.split_at_checked(places)?;
      self.0 = left;
      number.iter().try_fold(0, |sum, byte| {
         byte
            .is_ascii_digit()
            .then(|| sum * 10 + i64::from(byte - b'0'))
      })
   }

   fn mark(&mut self, any: &[u8]) -> Option<u8> {
      let (first, left) = self.0.split_first()?;
      any.contains(first).then(|| {
         self.0 = left;
         *first
      })
   }

   fn after(&mut self, mark: &[u8], places: usize, usual: RangeInclusive<i64>) -> Option<i64> {
      self.mark(mark)?;
      self.digits(places).filter(|number| usual.contains(number))
   }

   fn fraction(&mut self) -> Option<i64> {
      if self.mark(b".").is_none() {
         return Some(0);
      }
      let mut worth = 100;
      let mut millis = 0;
      let mut any = false;
      while let Some(digit) = self.mark(b"0123456789") {
         millis += i64::from(digit - b'0') * worth;
         worth /= 10;
         any = true;
      }
      any.then_some(millis)
   }

   fn zone(&mut self) -> Option<i64> {
      let sign = match self.mark(b"Zz+-") {
         Some(b'+') => 1,
         Some(b'-') => -1,
         _ => return Some(0),
      };
      let hours = self.digits(2)?;
      Some(sign * (hours * 60 + self.after(b":", 2, 0..=59)?))
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn every_day_goes_there_and_back() {
      let mut last = Date::of(-800_001);
      for number in -800_000..800_000 {
         let date = Date::of(number);
         assert!(date.exists() && date > last, "{date:?}");
         assert_eq!(date.number(), number);
         last = date;
      }
      assert_eq!(Date::of(0), Date::new(1970, 1, 1));
      assert_eq!(Date::of(19_782), Date::new(2024, 2, 29));
      assert!(!Date::new(1900, 2, 29).exists());
      assert!(Date::new(2000, 2, 29).exists());
      assert!(!Date::new(2026, 13, 1).exists());
   }

   #[test]
   fn a_day_comes_round_every_year() {
      let leap = Date::new(2024, 2, 29);
      let today = Date::new(2026, 3, 1).number();
      assert_eq!(leap.again(today - 1), Date::new(2026, 2, 28));
      assert_eq!(leap.again(today), Date::new(2027, 2, 28));
      assert_eq!(leap.in_year(2028), Date::new(2028, 2, 29));
      assert_eq!(Date::new(1999, 3, 1).again(today).number(), today);
   }

   #[test]
   fn far_away_times_do_no_harm() {
      let moment = Moment::at(u64::MAX, 3600);
      assert!(moment.date().exists());
      assert_eq!(moment.time().len(), 5);
   }

   #[test]
   fn a_moment_knows_its_day_and_time() {
      let moment = Moment::at(1_798_293_909_123, 3600);
      assert_eq!(moment.date().long(), "26 December 2026");
      assert_eq!(moment.date().short(), "26 Dec 2026");
      assert_eq!(moment.date().iso(), "2026-12-26");
      assert_eq!(moment.time(), "15:05");
      assert_eq!(moment.seconds(), "15:05:09");
      assert_eq!(WEEKDAYS[moment.weekday()], "Saturday");
      assert_eq!(moment.hour(), 15);
      assert_eq!(Moment::at(0, -60).date(), Date::new(1969, 12, 31));
      assert_eq!(Moment::at(0, -60).time(), "23:59");
   }

   #[test]
   fn times_from_discord_are_read() {
      for (text, ms) in [
         ("1970-01-01T00:00:00Z", 0),
         ("2026-12-26T14:05:09.123000+00:00", 1_798_293_909_123),
         ("2026-12-26T14:05:09.1Z", 1_798_293_909_100),
         ("2026-12-26T14:05:09", 1_798_293_909_000),
         ("2026-12-26T15:35:09+01:30", 1_798_293_909_000),
         ("2026-12-26T09:05:09-05:00", 1_798_293_909_000),
         ("1969-12-31T23:59:59Z", -1000),
      ] {
         assert_eq!(read_signed(text), Some(ms), "{text}");
      }
      assert_eq!(read("1969-12-31T23:59:59Z"), None);
   }

   #[test]
   fn anything_else_is_no_time() {
      for text in [
         "",
         "null",
         "2026-12-26",
         "2026-13-01T00:00:00Z",
         "2026-02-30T00:00:00Z",
         "2026-01-00T00:00:00Z",
         "2026-01-01T00:00Z",
         "2026-01-01T00:00:00+1",
         "2026-01-01T00:00:00.Z",
         "2026-01-01T00:00:00Z later",
         "2026-01-01Té",
      ] {
         assert_eq!(read_signed(text), None, "{text}");
      }
   }

   #[test]
   fn lengths_are_written_short_or_in_words() {
      for (ms, short, long) in [
         (0, "0 s", "0 seconds"),
         (59_999, "59 s", "59 seconds"),
         (MINUTE, "1 min", "1 minute"),
         (HOUR + 5 * MINUTE, "1 h 5 min", "1 hour"),
         (47 * HOUR, "1 d 23 h", "47 hours"),
         (59 * DAY, "59 d 0 h", "59 days"),
         (60 * DAY, "60 d 0 h", "2 months"),
         (730 * DAY, "730 d 0 h", "2 years"),
      ] {
         assert_eq!(span(ms), short);
         assert_eq!(words(ms), long);
      }
   }

   #[test]
   fn ids_carry_their_time() {
      let at = 1_798_329_600_000;
      assert_eq!(made(first_id(at)), at);
      assert_eq!(first_id(5), 0);
   }
}
