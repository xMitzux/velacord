use std::cell::RefCell;

use velacord::plugin::{
   commands::{
      Argument,
      Command,
      Outcome,
      Parameter,
      ParameterKind,
      Value as CommandValue,
      declare,
   },
   discord::get,
   host::{
      local_offset,
      now,
   },
   json::Value,
   log::{
      Level,
      write,
   },
   navigation::{
      NavigationError,
      open_message,
   },
   types::Place,
   ui::toast,
};

const DISCORD_EPOCH_MS: i64 = 1_420_070_400_000;
const SECOND_MS: i64 = 1_000;
const MINUTE_MS: i64 = 60_000;
const HOUR_MS: i64 = 3_600_000;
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
const HINT: &str = "Try a date like 2024-05-31, 31.05.2024 14:30, yesterday or 3d";

thread_local! {
   static COMMAND: RefCell<Option<Command>> = const { RefCell::new(None) };
}

#[derive(Debug, PartialEq, Eq)]
enum Moment {
   Local(i64),
   Ago(i64),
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

fn civil_from_days(days: i64) -> (i64, i64, i64) {
   let days = days + 719_468;
   let era = days.div_euclid(146_097);
   let day_of_era = days.rem_euclid(146_097);
   let year_of_era =
      (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
   let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
   let month_index = (5 * day_of_year + 2) / 153;
   let day = day_of_year - (153 * month_index + 2) / 5 + 1;
   let month = if month_index < 10 { month_index + 3 } else { month_index - 9 };
   (year_of_era + era * 400 + i64::from(month <= 2), month, day)
}

const fn days_in_month(year: i64, month: i64) -> i64 {
   match month {
      2 if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 => 29,
      2 => 28,
      4 | 6 | 9 | 11 => 30,
      _ => 31,
   }
}

fn digits(text: &str) -> Option<i64> {
   if text.is_empty() || text.len() > 4 || !text.bytes().all(|byte| byte.is_ascii_digit()) {
      return None;
   }
   text.parse().ok()
}

fn date_part(text: &str) -> Option<(i64, i64, i64)> {
   let (year, month, day) = if text.contains('-') {
      let mut parts = text.split('-');
      let year = digits(parts.next()?)?;
      let month = digits(parts.next()?)?;
      let day = digits(parts.next()?)?;
      if parts.next().is_some() {
         return None;
      }
      (year, month, day)
   } else if text.contains('.') {
      let mut parts = text.split('.');
      let day = digits(parts.next()?)?;
      let month = digits(parts.next()?)?;
      let year = match parts.next() {
         Some(year) if year.len() == 2 => 2000 + digits(year)?,
         Some(year) => digits(year)?,
         None => return None,
      };
      if parts.next().is_some_and(|rest| !rest.is_empty()) {
         return None;
      }
      (year, month, day)
   } else {
      return None;
   };
   ((1970..=9999).contains(&year)
      && (1..=12).contains(&month)
      && (1..=days_in_month(year, month)).contains(&day))
   .then_some((year, month, day))
}

fn time_part(text: &str) -> Option<i64> {
   let (hour, minute) = text.split_once(':')?;
   let (hour, minute) = (digits(hour)?, digits(minute)?);
   (hour < 24 && minute < 60).then_some(hour * HOUR_MS + minute * MINUTE_MS)
}

fn relative(text: &str) -> Option<i64> {
   let text = text.strip_suffix("ago").unwrap_or(text).trim();
   let split = text.find(|c: char| !c.is_ascii_digit())?;
   let (count, unit) = text.split_at(split);
   let count = digits(count)?;
   let unit_ms = match unit.trim() {
      "h" | "hr" | "hrs" | "hour" | "hours" => HOUR_MS,
      "d" | "day" | "days" => DAY_MS,
      "w" | "week" | "weeks" => 7 * DAY_MS,
      _ => return None,
   };
   Some(count * unit_ms)
}

fn parse_moment(input: &str, today_local_days: i64) -> Option<Moment> {
   let text = input.trim().to_lowercase();
   match text.as_str() {
      "today" => return Some(Moment::Local(today_local_days * DAY_MS)),
      "yesterday" => return Some(Moment::Local((today_local_days - 1) * DAY_MS)),
      _ => {},
   }
   if let Some(ago) = relative(&text) {
      return Some(Moment::Ago(ago));
   }
   let mut parts = text.splitn(2, [' ', 't']);
   let (year, month, day) = date_part(parts.next()?.trim_end_matches(','))?;
   let clock = match parts.next().map(str::trim) {
      Some(rest) if !rest.is_empty() => time_part(rest)?,
      _ => 0,
   };
   Some(Moment::Local(days_from_civil(year, month, day) * DAY_MS + clock))
}

fn offset_ms(at: i64) -> i64 {
   u64::try_from(at)
      .ok()
      .and_then(local_offset)
      .map_or(0, |seconds| i64::from(seconds) * SECOND_MS)
}

fn local_to_utc(local: i64) -> i64 {
   let guess = local - offset_ms(local);
   local - offset_ms(guess)
}

fn stamp(at: i64) -> String {
   let local = at + offset_ms(at);
   let (year, month, day) = civil_from_days(local.div_euclid(DAY_MS));
   let month_name = usize::try_from(month - 1)
      .ok()
      .and_then(|index| MONTHS.get(index))
      .copied()
      .unwrap_or("");
   let ms = local.rem_euclid(DAY_MS);
   format!("{day} {month_name} {year}, {:02}:{:02}", ms / HOUR_MS, ms / MINUTE_MS % 60)
}

fn after_snowflake(at: i64) -> u64 {
   u64::try_from(at - DISCORD_EPOCH_MS)
      .map_or(0, |since| (since << 22).saturating_sub(1))
}

fn sent_at(message: u64) -> i64 {
   i64::try_from(message >> 22).unwrap_or(0) + DISCORD_EPOCH_MS
}

async fn first_after(channel: u64, after: u64) -> Result<Option<u64>, ()> {
   let response = get(format!("/channels/{channel}/messages?after={after}&limit=1"))
      .await
      .map_err(|err| write(Level::Warn, &format!("jump-to-date: request failed: {}", err.name())))?;
   if !(200..300).contains(&response.status) {
      write(Level::Warn, &format!("jump-to-date: request returned {}", response.status));
      return Err(());
   }
   let list = Value::parse(&response.body).ok_or(())?;
   Ok(list
      .items()
      .iter()
      .filter_map(|message| {
         let id = message.get("id")?;
         id.unsigned().or_else(|| id.text()?.parse().ok())
      })
      .min())
}

async fn jump(input: &str, place: &Place) {
   let Some(channel) = place.channel else {
      toast("Open a channel first");
      return;
   };
   let current = i64::try_from(now()).unwrap_or(i64::MAX);
   let today = (current + offset_ms(current)).div_euclid(DAY_MS);
   let at = match parse_moment(input, today) {
      Some(Moment::Local(local)) => local_to_utc(local),
      Some(Moment::Ago(ago)) => current - ago,
      None => {
         toast(HINT);
         return;
      },
   };
   if at > current {
      toast("That date is in the future");
      return;
   }
   let message = match first_after(channel, after_snowflake(at)).await {
      Ok(Some(message)) => message,
      Ok(None) => {
         toast("No messages on or after that date in this channel");
         return;
      },
      Err(()) => {
         toast("Couldn't look up messages in this channel");
         return;
      },
   };
   match open_message(place.guild, channel, message) {
      Ok(()) => toast(&format!("Jumping to {}", stamp(sent_at(message)))),
      Err(NavigationError::TooFast) => toast("One moment, still jumping"),
      Err(err) => {
         write(Level::Warn, &format!("jump-to-date: open: {}", err.name()));
         toast("Couldn't jump to that message");
      },
   }
}

struct JumpToDate;

#[velacord_sdk::plugin(
   grants: [discord_read, navigation],
   description: "Adds /jumpdate to jump to the first message on or after a date in the channel you have open",
   version: "1.0.1",
   author: "Velacord",
   platform: "desktop",
   enabled: false,
)]
impl Plugin for JumpToDate {
   async fn init() -> Result<(), String> {
      let command = declare(
         0,
         "jumpdate",
         "Jump to the first message on or after a date",
         None,
         &[Parameter {
            name:        "date".to_owned(),
            description: "Like 2024-05-31, 31.05.2024 14:30, yesterday or 3d".to_owned(),
            kind:        ParameterKind::Text,
            required:    true,
         }],
      )
      .map_err(|err| format!("no /jumpdate: {err:?}"))?;
      COMMAND.set(Some(command));
      Ok(())
   }

   async fn command_with(_tag: u32, arguments: Vec<Argument>, place: Place) -> Outcome {
      let input = arguments.iter().find_map(|argument| {
         match &argument.value {
            CommandValue::Text(text) if argument.name == "date" => Some(text.clone()),
            _ => None,
         }
      });
      match input {
         Some(input) if !input.trim().is_empty() => jump(&input, &place).await,
         _ => toast(HINT),
      }
      Outcome::None
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   const MAY_31_2024: i64 = 19_874;

   #[test]
   fn reads_both_date_styles_and_times() {
      let day = MAY_31_2024 * DAY_MS;
      assert_eq!(parse_moment("2024-05-31", 0), Some(Moment::Local(day)));
      assert_eq!(parse_moment("31.05.2024", 0), Some(Moment::Local(day)));
      assert_eq!(parse_moment("31.5.24 14:30", 0), Some(Moment::Local(day + 14 * HOUR_MS + 30 * MINUTE_MS)));
      assert_eq!(parse_moment("2024-05-31T08:05", 0), Some(Moment::Local(day + 8 * HOUR_MS + 5 * MINUTE_MS)));
   }

   #[test]
   fn reads_relative_words() {
      assert_eq!(parse_moment("yesterday", 10), Some(Moment::Local(9 * DAY_MS)));
      assert_eq!(parse_moment("3d", 10), Some(Moment::Ago(3 * DAY_MS)));
      assert_eq!(parse_moment("2 weeks ago", 10), Some(Moment::Ago(14 * DAY_MS)));
   }

   #[test]
   fn rejects_nonsense() {
      assert_eq!(parse_moment("31.02.2024", 0), None);
      assert_eq!(parse_moment("2024-13-01", 0), None);
      assert_eq!(parse_moment("31.05.2024 25:00", 0), None);
      assert_eq!(parse_moment("soon", 0), None);
   }

   #[test]
   fn snowflakes_follow_the_discord_epoch() {
      assert_eq!(after_snowflake(DISCORD_EPOCH_MS - 5), 0);
      assert_eq!(sent_at(after_snowflake(DISCORD_EPOCH_MS + 1000) + 1), DISCORD_EPOCH_MS + 1000);
      assert_eq!(civil_from_days(MAY_31_2024), (2024, 5, 31));
   }
}
