use crate::velacord::plugin::host::local_offset;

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

fn new_year(year: i64) -> i64 {
   let whole = year - 1;
   whole * 365 + whole.div_euclid(4) - whole.div_euclid(100) + whole.div_euclid(400) - 719_162
}

fn month_lengths(year: i64) -> [i64; 12] {
   let february = new_year(year + 1) - new_year(year) - 337;
   [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31]
}

fn civil(days: i64) -> (i64, usize, i64) {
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
