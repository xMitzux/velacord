use crate::velacord::plugin::{
   host::local_offset,
   log::{
      Level,
      write,
   },
   stores::{
      Cell,
      sql,
   },
};

pub const DISCORD_EPOCH_MS: u64 = 1_420_070_400_000;
pub const DAY_MS: u64 = 86_400_000;
pub const LIST_CAP: usize = 200;
pub const YELLOW: u32 = 0x00F0_B232;
pub const VIOLET: u32 = 0x007C_5CF6;
pub const GREY: u32 = 0x0094_9BA4;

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

pub fn created_ms(id: u64) -> u64 {
   (id >> 22) + DISCORD_EPOCH_MS
}

fn shifted(at: u64) -> i64 {
   let offset = local_offset(at).unwrap_or(0);
   i64::try_from(at)
      .unwrap_or(i64::MAX)
      .saturating_add(i64::from(offset) * 1000)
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

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
   let year = if month <= 2 { year - 1 } else { year };
   let era = year.div_euclid(400);
   let year_of_era = year - era * 400;
   let month_from_march = (month + 9) % 12;
   let day_of_year = (153 * month_from_march + 2) / 5 + day - 1;
   let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
   era * 146_097 + day_of_era - 719_468
}

pub fn local_day(at: u64) -> i64 {
   shifted(at).div_euclid(86_400_000)
}

pub fn month_of(at: u64) -> (i64, usize) {
   let (year, month, _) = civil(local_day(at));
   (year, month)
}

pub fn month_name(month: usize) -> &'static str {
   MONTHS.get(month).copied().unwrap_or("")
}

pub fn short_month(year: i64, month: usize) -> String {
   let name = month_name(month);
   format!("{} {year}", name.get(0..3).unwrap_or(name))
}

pub fn date(at: u64) -> String {
   let (year, month, day) = civil(local_day(at));
   format!("{day} {} {year}", month_name(month))
}

pub fn iso_ms(text: &str) -> Option<u64> {
   let year: i64 = text.get(0..4)?.parse().ok()?;
   let month: i64 = text.get(5..7)?.parse().ok()?;
   let day: i64 = text.get(8..10)?.parse().ok()?;
   let hour: i64 = text.get(11..13).and_then(|part| part.parse().ok()).unwrap_or(0);
   let minute: i64 = text.get(14..16).and_then(|part| part.parse().ok()).unwrap_or(0);
   let second: i64 = text.get(17..19).and_then(|part| part.parse().ok()).unwrap_or(0);
   let mut offset_minutes = 0;
   if let Some(tail) = text.get(19..) {
      let zone = tail.trim_start_matches(|letter: char| letter == '.' || letter.is_ascii_digit());
      if let (Some(sign), Some(hours), Some(minutes)) =
         (zone.chars().next(), zone.get(1..3), zone.get(4..6))
         && (sign == '+' || sign == '-')
         && let (Ok(hours), Ok(minutes)) = (hours.parse::<i64>(), minutes.parse::<i64>())
      {
         offset_minutes = (hours * 60 + minutes) * if sign == '-' { -1 } else { 1 };
      }
   }
   let seconds = days_from_civil(year, month, day) * 86_400 + hour * 3600 + minute * 60 + second
      - offset_minutes * 60;
   u64::try_from(seconds).ok().map(|seconds| seconds * 1000)
}

pub fn plural(count: usize, one: &str, many: &str) -> String {
   if count == 1 {
      format!("1 {one}")
   } else {
      format!("{count} {many}")
   }
}

pub fn span_words(ms: u64) -> String {
   let days = usize::try_from(ms / DAY_MS).unwrap_or(0);
   let years = days / 365;
   let months = days % 365 / 30;
   if years > 0 && months > 0 {
      format!("{}, {}", plural(years, "year", "years"), plural(months, "month", "months"))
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

pub fn cell_text(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Integer(number) => Some(number.to_string()),
      Cell::Real(number) => Some(number.to_string()),
      Cell::Null => None,
   }
   .filter(|text| !text.is_empty())
}

pub async fn rows(query: &str, args: Vec<String>) -> Vec<Vec<Cell>> {
   match sql(query.to_owned(), args).await {
      Ok(found) => found.rows,
      Err(err) => {
         write(Level::Debug, &format!("reading the cache: {err}"));
         Vec::new()
      },
   }
}

pub async fn first_row(query: &str, args: Vec<String>) -> Vec<Cell> {
   rows(query, args).await.into_iter().next().unwrap_or_default()
}

pub async fn server_name(guild: u64) -> Option<String> {
   let row = first_row(
      "SELECT json_extract(CAST(v AS TEXT), '$.properties.name'), \
       json_extract(CAST(v AS TEXT), '$.name') FROM guilds WHERE k = ? LIMIT 1",
      vec![format!("{guild:020}")],
   )
   .await;
   cell_text(row.first()).or_else(|| cell_text(row.get(1)))
}
