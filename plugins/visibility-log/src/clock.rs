use crate::velacord::plugin::host::{
   local_offset,
   now,
};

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

pub fn day_start(at: u64) -> u64 {
   let into_day = shifted(at).rem_euclid(DAY_MS);
   at.saturating_sub(u64::try_from(into_day).unwrap_or(0))
}
