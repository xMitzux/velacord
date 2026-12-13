#![allow(dead_code)]

use crate::velacord::plugin::host::{
   local_offset,
   now,
};

const MONTHS: [&str; 12] = [
   "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const DAY_MS: i64 = 86_400_000;

fn shifted(at: u64) -> i64 {
   let offset = local_offset(at).unwrap_or(0);
   i64::try_from(at)
      .unwrap_or(i64::MAX)
      .saturating_add(i64::from(offset) * 1000)
}

pub fn day(at: u64) -> i64 {
   shifted(at).div_euclid(DAY_MS)
}

pub fn civil(days: i64) -> (i64, usize, i64) {
   let shifted_days = days + 719_468;
   let era = shifted_days.div_euclid(146_097);
   let day_of_era = shifted_days.rem_euclid(146_097);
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
   let (year, month, day_of_month) = civil(day(at));
   format!("{day_of_month} {} {year}", MONTHS[month])
}

pub fn time(at: u64) -> String {
   let ms = shifted(at).rem_euclid(DAY_MS);
   format!("{:02}:{:02}", ms / 3_600_000, ms / 60_000 % 60)
}

pub fn stamp(at: u64) -> String {
   if day(at) == day(now()) {
      format!("Today, {}", time(at))
   } else {
      format!("{}, {}", date(at), time(at))
   }
}

pub fn ago(at: u64) -> String {
   let gone = now().saturating_sub(at);
   if gone < 60_000 {
      "just now".to_owned()
   } else if gone < 3_600_000 {
      format!("{} min ago", gone / 60_000)
   } else if gone < 86_400_000 {
      format!("{} h ago", gone / 3_600_000)
   } else {
      stamp(at)
   }
}

pub fn span(ms: u64) -> String {
   let seconds = ms / 1000;
   if seconds < 60 {
      return format!("{seconds} s");
   }
   let minutes = seconds / 60;
   if minutes < 60 {
      return format!("{minutes} min");
   }
   let hours = minutes / 60;
   if hours < 24 {
      return format!("{hours} h {} min", minutes % 60);
   }
   format!("{} d {} h", hours / 24, hours % 24)
}

pub fn hour(at: u64) -> usize {
   usize::try_from(shifted(at).rem_euclid(DAY_MS) / 3_600_000).unwrap_or(0)
}

pub fn into_hour(at: u64) -> u64 {
   u64::try_from(shifted(at).rem_euclid(3_600_000)).unwrap_or(0)
}
