use crate::calendar::{
   DAY,
   Moment,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClockStyle {
   ShortTime,
   LongTime,
   ShortDate,
   LongDate,
   DateAndTime,
   DayDateAndTime,
   Relative,
}

impl ClockStyle {
   pub(super) fn of(letter: &str) -> Option<Self> {
      let known = [
         ("R", Self::Relative),
         ("f", Self::DateAndTime),
         ("F", Self::DayDateAndTime),
         ("d", Self::ShortDate),
         ("D", Self::LongDate),
         ("t", Self::ShortTime),
         ("T", Self::LongTime),
      ];
      let (_, style) = known.into_iter().find(|(known, _)| *known == letter)?;
      Some(style)
   }
}

const WEEK_FROM_1970: [&str; 7] = [
   "Thursday",
   "Friday",
   "Saturday",
   "Sunday",
   "Monday",
   "Tuesday",
   "Wednesday",
];

const MONTHS: [&str; 12] = [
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

#[derive(Clone, Copy, Debug)]
pub struct Clock {
   pub offset:   fn(i64) -> i64,
   pub half_day: bool,
}

impl Clock {
   #[must_use]
   pub const fn local(half_day: bool) -> Self {
      Self {
         offset: offset_here,
         half_day,
      }
   }

   #[must_use]
   pub const fn utc(half_day: bool) -> Self {
      Self {
         offset: |_| 0,
         half_day,
      }
   }

   fn time(&self, moment: &Moment, with_seconds: bool) -> String {
      let seconds = if with_seconds {
         format!(":{:02}", moment.second)
      } else {
         String::new()
      };
      let (hour, minute) = (moment.hour, moment.minute);
      if !self.half_day {
         return format!("{hour:02}:{minute:02}{seconds}");
      }
      let half = if hour < 12 { "AM" } else { "PM" };
      let shown = (hour + 11) % 12 + 1;
      format!("{shown}:{minute:02}{seconds} {half}")
   }

   #[must_use]
   pub fn format(&self, secs: i64, style: ClockStyle, now: i64) -> String {
      let here = secs.saturating_add((self.offset)(secs));
      let moment = Moment::at(here);
      let Moment {
         year, month, day, ..
      } = moment;
      let date = || format!("{} {day}, {year}", MONTHS[month - 1]);
      match style {
         ClockStyle::Relative => distance(secs, now),
         ClockStyle::ShortTime => self.time(&moment, false),
         ClockStyle::LongTime => self.time(&moment, true),
         ClockStyle::ShortDate => format!("{month:02}/{day:02}/{year}"),
         ClockStyle::LongDate => date(),
         ClockStyle::DateAndTime => format!("{} at {}", date(), self.time(&moment, false)),
         ClockStyle::DayDateAndTime => {
            let weekday = usize::try_from(here.div_euclid(DAY).rem_euclid(7));
            let weekday = WEEK_FROM_1970[weekday.expect("a week has seven days")];
            format!("{weekday}, {} at {}", date(), self.time(&moment, false))
         },
      }
   }
}

struct Unit {
   one:       &'static str,
   many:      &'static str,
   secs:      u64,
   one_until: u64,
   until:     u64,
}

const HOUR: u64 = 3600;
const WHOLE_DAY: u64 = 24 * HOUR;
const JUST_NOW: u64 = 45;

const UNITS: [Unit; 5] = [
   Unit {
      one:       "a minute",
      many:      "minutes",
      secs:      60,
      one_until: 90,
      until:     45 * 60,
   },
   Unit {
      one:       "an hour",
      many:      "hours",
      secs:      HOUR,
      one_until: 90 * 60,
      until:     22 * HOUR,
   },
   Unit {
      one:       "a day",
      many:      "days",
      secs:      WHOLE_DAY,
      one_until: 36 * HOUR,
      until:     26 * WHOLE_DAY,
   },
   Unit {
      one:       "a month",
      many:      "months",
      secs:      30 * WHOLE_DAY,
      one_until: 45 * WHOLE_DAY,
      until:     320 * WHOLE_DAY,
   },
   Unit {
      one:       "a year",
      many:      "years",
      secs:      365 * WHOLE_DAY,
      one_until: 548 * WHOLE_DAY,
      until:     u64::MAX,
   },
];

fn distance(secs: i64, now: i64) -> String {
   let ahead = secs.saturating_sub(now);
   let span = ahead.unsigned_abs();
   let unit = UNITS.iter().find(|unit| span < unit.until);
   let words = match unit.filter(|_| span >= JUST_NOW) {
      None => "a few seconds".to_owned(),
      Some(unit) if span < unit.one_until => unit.one.to_owned(),
      Some(unit) => format!("{} {}", (span + unit.secs / 2) / unit.secs, unit.many),
   };
   if ahead < 0 {
      format!("{words} ago")
   } else {
      format!("in {words}")
   }
}

#[must_use]
pub fn offset_here(secs: i64) -> i64 {
   let at = u64::try_from(secs)
      .ok()
      .and_then(|secs| secs.checked_mul(1000));
   at.and_then(utc_offset).map_or(0, i64::from)
}

#[must_use]
pub fn utc_offset(at: u64) -> Option<i32> {
   system::offset(i64::try_from(at / 1000).ok()?)
}

#[must_use]
pub fn half_day() -> bool {
   system::half_day()
}

#[cfg(windows)]
mod system {
   use std::{
      ffi::c_void,
      ptr,
   };

   use super::Moment;

   #[repr(C)]
   #[derive(Default)]
   struct SystemTime {
      year:         u16,
      month:        u16,
      weekday:      u16,
      day:          u16,
      hour:         u16,
      minute:       u16,
      second:       u16,
      milliseconds: u16,
   }

   const FIRST_YEAR: u16 = 1601;
   const LAST_YEAR: u16 = 30_827;
   const SHOWS_TIMES_AS: u32 = 0x1003;

   #[link(name = "kernel32")]
   unsafe extern "system" {
      fn SystemTimeToTzSpecificLocalTime(
         zone: *const c_void,
         utc: *const SystemTime,
         local: *mut SystemTime,
      ) -> i32;
      fn GetLocaleInfoEx(locale: *const u16, kind: u32, text: *mut u16, size: i32) -> i32;
   }

   pub fn offset(secs: i64) -> Option<i32> {
      let utc = Moment::at(secs);
      let small = |part: i64| u16::try_from(part).ok();
      let given = SystemTime {
         year: small(utc.year).filter(|year| (FIRST_YEAR..=LAST_YEAR).contains(year))?,
         month: u16::try_from(utc.month).ok()?,
         day: small(utc.day)?,
         hour: small(utc.hour)?,
         minute: small(utc.minute)?,
         second: small(utc.second)?,
         ..SystemTime::default()
      };
      let mut local = SystemTime::default();
      let converted =
         unsafe { SystemTimeToTzSpecificLocalTime(ptr::null(), &raw const given, &raw mut local) };
      if converted == 0 {
         return None;
      }
      let local = Moment {
         year:   local.year.into(),
         month:  local.month.into(),
         day:    local.day.into(),
         hour:   local.hour.into(),
         minute: local.minute.into(),
         second: local.second.into(),
      };
      i32::try_from(local.secs() - secs).ok()
   }

   pub fn half_day() -> bool {
      let mut text = [0; 80];
      let size = i32::try_from(text.len()).expect("a short text");
      let len = unsafe { GetLocaleInfoEx(ptr::null(), SHOWS_TIMES_AS, text.as_mut_ptr(), size) };
      let shown = &text[..usize::try_from(len).unwrap_or(0)];
      let hour = shown
         .iter()
         .find(|&&letter| [u16::from(b'h'), u16::from(b'H')].contains(&letter));
      hour.is_none_or(|&letter| letter == u16::from(b'h'))
   }
}

#[cfg(unix)]
mod system {
   pub fn offset(secs: i64) -> Option<i32> {
      let secs = libc::time_t::try_from(secs).ok()?;
      let mut local = std::mem::MaybeUninit::<libc::tm>::uninit();
      let filled = unsafe { libc::localtime_r(&raw const secs, local.as_mut_ptr()) };
      if filled.is_null() {
         return None;
      }
      let local = unsafe { local.assume_init() };
      i32::try_from(local.tm_gmtoff).ok()
   }

   pub fn half_day() -> bool {
      let set = |name| std::env::var(name).ok().filter(|value| !value.is_empty());
      let mut names = ["LC_ALL", "LC_TIME", "LANG"].into_iter();
      names
         .find_map(set)
         .is_none_or(|locale| super::counts_to_twelve(&locale))
   }
}

#[cfg(any(unix, test))]
fn counts_to_twelve(locale: &str) -> bool {
   const PLACES: [(&str, &str); 10] = [
      ("ar", "EG SA"),
      ("bn", "BD"),
      ("en", "US CA AU NZ IN PH"),
      ("es", "US MX"),
      ("fil", "PH"),
      ("hi", "IN"),
      ("ko", "KR"),
      ("ur", "PK"),
      ("zh", "TW"),
      ("C POSIX en", ""),
   ];
   let name = locale.split(['.', '@']).next().unwrap_or_default();
   let (language, place) = name.split_once(['_', '-']).unwrap_or((name, ""));
   let named = |list: &str, wanted: &str| {
      let mut list = list.split(' ');
      list.any(|known| known == wanted)
   };
   PLACES
      .iter()
      .any(|(languages, places)| named(languages, language) && named(places, place))
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn half_days_are_only_used_where_people_do() {
      for locale in [
         "en_US.UTF-8",
         "en-CA",
         "en",
         "C",
         "POSIX",
         "fil_PH@x",
         "zh_TW",
      ] {
         assert!(counts_to_twelve(locale), "{locale}");
      }
      for locale in [
         "en_GB.UTF-8",
         "de_DE@euro",
         "de",
         "zh_CN",
         "es_ES",
         "xen_US",
         "",
      ] {
         assert!(!counts_to_twelve(locale), "{locale}");
      }
   }

   #[test]
   fn the_clock_of_this_computer_is_plausible() {
      let offset = utc_offset(1_798_351_869_000).expect("this computer has a time zone");
      assert!(offset.abs() <= 14 * 3600 && offset % 900 == 0, "{offset}");
      assert_eq!(offset_here(1_798_351_869), i64::from(offset));
      assert_eq!(offset_here(-5), 0);
      assert!(utc_offset(u64::MAX).is_none_or(|offset| offset.abs() <= 14 * 3600));
   }

   #[test]
   fn distances_change_words_at_the_right_second() {
      for (secs, words) in [
         (0, "in a few seconds"),
         (44, "in a few seconds"),
         (45, "in a minute"),
         (90, "in 2 minutes"),
         (2_699, "in 45 minutes"),
         (2_700, "in an hour"),
         (5_400, "in 2 hours"),
         (79_199, "in 22 hours"),
         (-79_200, "a day ago"),
         (-129_600, "2 days ago"),
         (-2_246_400, "a month ago"),
         (-3_888_000, "2 months ago"),
         (-27_648_000, "a year ago"),
         (-47_347_200, "2 years ago"),
      ] {
         assert_eq!(distance(secs, 0), words, "{secs}");
      }
   }
}
