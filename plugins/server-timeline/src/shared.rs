use velacord_sdk::clock;

pub const ONE_DAY: u64 = 86_400_000;
pub const LIST_CAP: usize = 200;

pub const YELLOW: u32 = 0x00F0_B232;
pub const VIOLET: u32 = 0x007C_5CF6;
pub const GREY: u32 = 0x0094_9BA4;

pub fn created_on(id: u64) -> String {
   clock::long_date(clock::made(id))
}

pub fn plural(count: usize, one: &str, many: &str) -> String {
   if count == 1 {
      format!("1 {one}")
   } else {
      format!("{count} {many}")
   }
}

pub fn span_words(ms: u64) -> String {
   let days = usize::try_from(ms / ONE_DAY).unwrap_or(0);
   let years = days / 365;
   let months = days % 365 / 30;
   if years > 0 && months > 0 {
      format!(
         "{}, {}",
         plural(years, "year", "years"),
         plural(months, "month", "months")
      )
   } else if years > 0 {
      plural(years, "year", "years")
   } else if months > 0 {
      plural(months, "month", "months")
   } else if days > 0 {
      plural(days, "day", "days")
   } else {
      "less than a day".to_owned()
   }
}

pub fn more_line(hidden: usize) -> String {
   format!("and {hidden} more")
}
