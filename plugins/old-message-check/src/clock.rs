#![allow(dead_code)]

use crate::velacord::plugin::host::{
   local_offset,
   now,
};

pub const DISCORD_EPOCH_MS: u64 = 1_420_070_400_000;
const DAY_MS: i64 = 86_400_000;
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

pub const fn snowflake_ms(id: u64) -> u64 {
   (id >> 22) + DISCORD_EPOCH_MS
}

fn shifted(at: u64) -> i64 {
   let offset = local_offset(at).unwrap_or(0);
   i64::try_from(at)
      .unwrap_or(i64::MAX)
      .saturating_add(i64::from(offset) * 1000)
}

fn day_number(at: u64) -> i64 {
   shifted(at).div_euclid(DAY_MS)
}

fn civil(days: i64) -> (i64, usize, i64) {
   let moved = days + 719_468;
   let era = moved.div_euclid(146_097);
   let day_of_era = moved.rem_euclid(146_097);
   let year_of_era =
      (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
   let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
   let month_index = (5 * day_of_year + 2) / 153;
   let day_of_month = day_of_year - (153 * month_index + 2) / 5 + 1;
   let month = if month_index < 10 {
      month_index + 3
   } else {
      month_index - 9
   };
   let year = year_of_era + era * 400 + i64::from(month <= 2);
   (year, usize::try_from(month - 1).unwrap_or(0), day_of_month)
}

pub fn date(at: u64) -> String {
   let (year, month, day_of_month) = civil(day_number(at));
   format!("{day_of_month} {} {year}", MONTHS[month % 12])
}

pub fn time(at: u64) -> String {
   let ms = shifted(at).rem_euclid(DAY_MS);
   format!("{:02}:{:02}", ms / 3_600_000, ms / 60_000 % 60)
}

pub fn full(at: u64) -> String {
   format!("{}, {}", date(at), time(at))
}

pub fn short(at: u64) -> String {
   if day_number(at) == day_number(now()) {
      format!("Today, {}", time(at))
   } else {
      full(at)
   }
}

pub fn span(ms: u64) -> String {
   let plural = |count: u64, word: &str| {
      if count == 1 {
         format!("1 {word}")
      } else {
         format!("{count} {word}s")
      }
   };
   let minutes = ms / 60_000;
   if minutes < 1 {
      return plural(ms / 1000, "second");
   }
   if minutes < 60 {
      return plural(minutes, "minute");
   }
   let hours = minutes / 60;
   if hours < 48 {
      return plural(hours, "hour");
   }
   let days = hours / 24;
   if days < 60 {
      return plural(days, "day");
   }
   if days < 730 {
      return plural(days / 30, "month");
   }
   plural(days / 365, "year")
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
   let year = if month <= 2 { year - 1 } else { year };
   let era = year.div_euclid(400);
   let year_of_era = year - era * 400;
   let shifted_month = if month > 2 { month - 3 } else { month + 9 };
   let day_of_year = (153 * shifted_month + 2) / 5 + day - 1;
   let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
   era * 146_097 + day_of_era - 719_468
}

pub fn iso_ms(text: &str) -> Option<u64> {
   let number = |range: std::ops::Range<usize>| text.get(range)?.parse::<i64>().ok();
   let year = number(0..4)?;
   let month = number(5..7)?;
   let day = number(8..10)?;
   let hour = number(11..13)?;
   let minute = number(14..16)?;
   let second = number(17..19)?;
   let rest = text.get(19..).unwrap_or("");
   let mut millis = 0;
   let mut zone = rest;
   if let Some(fraction) = rest.strip_prefix('.') {
      let digits = fraction.chars().take_while(char::is_ascii_digit).collect::<String>();
      let padded = format!("{digits:0<3}");
      millis = padded.get(0..3)?.parse::<i64>().ok()?;
      zone = &fraction[digits.len()..];
   }
   let offset_minutes = match zone.chars().next() {
      Some(sign @ ('+' | '-')) => {
         let hours = zone.get(1..3)?.parse::<i64>().ok()?;
         let minutes = zone.get(4..6).and_then(|part| part.parse::<i64>().ok()).unwrap_or(0);
         let total = hours * 60 + minutes;
         if sign == '+' { total } else { -total }
      },
      _ => 0,
   };
   let days = days_from_civil(year, month, day);
   let seconds = days * 86_400 + hour * 3600 + minute * 60 + second - offset_minutes * 60;
   u64::try_from(seconds * 1000 + millis).ok()
}

pub fn day_key(at: u64) -> i64 {
   day_number(at)
}

pub fn ago(at: u64) -> String {
   let current = now();
   if at >= current {
      return "just now".to_owned();
   }
   format!("{} ago", span(current - at))
}

pub fn day_start(at: u64) -> u64 {
   let into_day = shifted(at).rem_euclid(DAY_MS);
   at.saturating_sub(u64::try_from(into_day).unwrap_or(0))
}
