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

fn new_year(year: i64) -> i64 {
   let whole = year - 1;
   whole * 365 + whole.div_euclid(4) - whole.div_euclid(100) + whole.div_euclid(400) - 719_162
}

fn month_lengths(year: i64) -> [i64; 12] {
   let february = new_year(year + 1) - new_year(year) - 337;
   [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31]
}

pub fn civil(days: i64) -> (i64, usize, i64) {
   let guess = 1970 + (days * 400).div_euclid(146_097);
   let year = guess + i64::from(new_year(guess + 1) <= days) - i64::from(new_year(guess) > days);
   let mut left = days - new_year(year);
   let mut month = 0;
   for length in month_lengths(year) {
      if left < length {
         break;
      }
      left -= length;
      month += 1;
   }
   (year, month, left + 1)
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
