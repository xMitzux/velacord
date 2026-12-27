use crate::velacord::plugin::{
   host::local_offset,
   json::{
      Kind,
      Value,
   },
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
pub const LIST_CAP: usize = 200;

pub const RED: u32 = 0x00F2_3F43;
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

pub fn local_day(at: u64) -> i64 {
   shifted(at).div_euclid(86_400_000)
}

pub fn month_name(month: usize) -> &'static str {
   MONTHS.get(month).copied().unwrap_or("")
}

pub fn date(at: u64) -> String {
   let (year, month, day) = civil(local_day(at));
   format!("{day} {} {year}", month_name(month))
}

pub fn created_on(id: u64) -> String {
   date(created_ms(id))
}

pub fn plural(count: usize, one: &str, many: &str) -> String {
   if count == 1 {
      format!("1 {one}")
   } else {
      format!("{count} {many}")
   }
}

pub fn more_line(hidden: usize) -> String {
   format!("and {hidden} more")
}

pub fn snowflake(value: Option<Value>) -> Option<u64> {
   let value = value?;
   match value.kind() {
      Kind::Text => value.text()?.trim().parse().ok(),
      _ => value.unsigned(),
   }
   .filter(|id| *id != 0)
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

pub async fn user_name(user: u64) -> Option<String> {
   let row = first_row(
      "SELECT json_extract(CAST(v AS TEXT), '$.global_name'), \
       json_extract(CAST(v AS TEXT), '$.username') FROM users WHERE k = ? LIMIT 1",
      vec![format!("{user:020}")],
   )
   .await;
   cell_text(row.first()).or_else(|| cell_text(row.get(1)))
}

pub fn id_list(text: &str) -> Vec<u64> {
   let Some(list) = Value::parse(text) else {
      return Vec::new();
   };
   list
      .items()
      .into_iter()
      .filter_map(|item| {
         match item.kind() {
            Kind::Object => snowflake(item.get("id")),
            _ => snowflake(Some(item)),
         }
      })
      .collect()
}
