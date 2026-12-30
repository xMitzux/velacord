use velacord_sdk::{
   Spot,
   Trouble,
   app,
   clock,
   clock::Date,
   commands,
   commands::{
      Call,
      Field,
      Slash,
   },
   rest,
   screen,
   travel,
};

const SECOND_MS: i64 = 1_000;
const ONE_MINUTE: i64 = 60_000;
const HOUR_MS: i64 = 3_600_000;
const ONE_DAY: i64 = 86_400_000;
const HINT: &str = "Try a date like 2024-05-31, 31.05.2024 14:30, yesterday or 3d";

#[derive(Debug, PartialEq, Eq)]
enum Moment {
   Local(i64),
   Ago(i64),
}

fn digits(text: &str) -> Option<i64> {
   if text.is_empty() || text.len() > 4 || !text.bytes().all(|byte| byte.is_ascii_digit()) {
      return None;
   }
   text.parse().ok()
}

fn date_part(text: &str) -> Option<Date> {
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
   let date = Date::new(year, month, day);
   ((1970..=9999).contains(&year) && date.exists()).then_some(date)
}

fn time_part(text: &str) -> Option<i64> {
   let (hour, minute) = text.split_once(':')?;
   let (hour, minute) = (digits(hour)?, digits(minute)?);
   (hour < 24 && minute < 60).then_some(hour * HOUR_MS + minute * ONE_MINUTE)
}

fn relative(text: &str) -> Option<i64> {
   let text = text.strip_suffix("ago").unwrap_or(text).trim();
   let split = text.find(|c: char| !c.is_ascii_digit())?;
   let (count, unit) = text.split_at(split);
   let count = digits(count)?;
   let unit_ms = match unit.trim() {
      "h" | "hr" | "hrs" | "hour" | "hours" => HOUR_MS,
      "d" | "day" | "days" => ONE_DAY,
      "w" | "week" | "weeks" => 7 * ONE_DAY,
      _ => return None,
   };
   Some(count * unit_ms)
}

fn parse_moment(input: &str, today_local_days: i64) -> Option<Moment> {
   let text = input.trim().to_lowercase();
   match text.as_str() {
      "today" => return Some(Moment::Local(today_local_days * ONE_DAY)),
      "yesterday" => return Some(Moment::Local((today_local_days - 1) * ONE_DAY)),
      _ => {},
   }
   if let Some(ago) = relative(&text) {
      return Some(Moment::Ago(ago));
   }
   let mut parts = text.splitn(2, [' ', 't']);
   let date = date_part(parts.next()?.trim_end_matches(','))?;
   let clock = match parts.next().map(str::trim) {
      Some(rest) if !rest.is_empty() => time_part(rest)?,
      _ => 0,
   };
   Some(Moment::Local(date.number() * ONE_DAY + clock))
}

fn offset_ms(at: i64) -> i64 {
   u64::try_from(at)
      .ok()
      .and_then(app::utc_offset)
      .map_or(0, |seconds| i64::from(seconds) * SECOND_MS)
}

fn local_to_utc(local: i64) -> i64 {
   let guess = local - offset_ms(local);
   local - offset_ms(guess)
}

fn before(at: i64) -> u64 {
   clock::first_id(u64::try_from(at).unwrap_or(0)).saturating_sub(1)
}

async fn first_after(channel: u64, after: u64) -> Result<Option<u64>, ()> {
   let response = rest::get(format!(
      "/channels/{channel}/messages?after={after}&limit=1"
   ))
   .await
   .map_err(|err| app::warn(&format!("jump-to-date: request failed: {}", err.name())))?;
   if !(200..300).contains(&response.status) {
      app::warn(&format!(
         "jump-to-date: request returned {}",
         response.status
      ));
      return Err(());
   }
   let list = response.body.tree().ok_or(())?;
   Ok(list
      .items()
      .iter()
      .filter_map(|message| {
         let id = message.at("id")?;
         id.as_id().or_else(|| id.as_text()?.parse().ok())
      })
      .min())
}

async fn jump(input: &str, place: &Spot) {
   let Some(channel) = place.channel else {
      screen::toast("Go to a channel before you do this");
      return;
   };
   let current = i64::try_from(app::clock()).unwrap_or(i64::MAX);
   let today = (current + offset_ms(current)).div_euclid(ONE_DAY);
   let at = match parse_moment(input, today) {
      Some(Moment::Local(local)) => local_to_utc(local),
      Some(Moment::Ago(ago)) => current - ago,
      None => {
         screen::toast(HINT);
         return;
      },
   };
   if at > current {
      screen::toast("That date is in the future");
      return;
   }
   let message = match first_after(channel, before(at)).await {
      Ok(Some(message)) => message,
      Ok(None) => {
         screen::toast("No messages on or after that date in this channel");
         return;
      },
      Err(()) => {
         screen::toast("Couldn't look up messages in this channel");
         return;
      },
   };
   match travel::to_message(place.guild, channel, message) {
      Ok(()) => {
         screen::toast(&format!(
            "Jumping to {}",
            clock::long_stamp(clock::made(message))
         ))
      },
      Err(Trouble::TooSoon) => screen::toast("One moment, still jumping"),
      Err(err) => {
         app::warn(&format!("jump-to-date: open: {}", err.name()));
         screen::toast("Couldn't jump to that message");
      },
   }
}

struct JumpToDate;

#[velacord_sdk::plugin(
   description: "Adds /jumpdate to jump to the first message on or after a date in the channel you have open",
   version: "1.0.2",
   author: "Velacord",
   platform: "desktop",
   enabled: false,
)]
impl Plugin for JumpToDate {
   async fn start() -> Result<(), String> {
      Slash::new("jumpdate", "Jump to the first message on or after a date")
         .asks([Field::text("date", "Like 2024-05-31, 31.05.2024 14:30, yesterday or 3d").needed()])
         .needed(0u32)?;
      Ok(())
   }

   async fn run(
      _tag: u32,
      Call {
         given: arguments,
         spot: place,
         ..
      }: Call,
   ) -> commands::Answer {
      let input = arguments.iter().find_map(|argument| {
         match &argument.1 {
            commands::Given::Text(text) if argument.0 == "date" => Some(text.clone()),
            _ => None,
         }
      });
      match input {
         Some(input) if !input.trim().is_empty() => jump(&input, &place).await,
         _ => screen::toast(HINT),
      }
      commands::Answer::Nothing
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   const MAY_31_2024: i64 = 19_874;

   #[test]
   fn reads_both_date_styles_and_times() {
      let day = MAY_31_2024 * ONE_DAY;
      assert_eq!(parse_moment("2024-05-31", 0), Some(Moment::Local(day)));
      assert_eq!(parse_moment("31.05.2024", 0), Some(Moment::Local(day)));
      assert_eq!(
         parse_moment("31.5.24 14:30", 0),
         Some(Moment::Local(day + 14 * HOUR_MS + 30 * ONE_MINUTE))
      );
      assert_eq!(
         parse_moment("2024-05-31T08:05", 0),
         Some(Moment::Local(day + 8 * HOUR_MS + 5 * ONE_MINUTE))
      );
   }

   #[test]
   fn reads_relative_words() {
      assert_eq!(
         parse_moment("yesterday", 10),
         Some(Moment::Local(9 * ONE_DAY))
      );
      assert_eq!(parse_moment("3d", 10), Some(Moment::Ago(3 * ONE_DAY)));
      assert_eq!(
         parse_moment("2 weeks ago", 10),
         Some(Moment::Ago(14 * ONE_DAY))
      );
   }

   #[test]
   fn rejects_nonsense() {
      assert_eq!(parse_moment("31.02.2024", 0), None);
      assert_eq!(parse_moment("2024-13-01", 0), None);
      assert_eq!(parse_moment("31.05.2024 25:00", 0), None);
      assert_eq!(parse_moment("soon", 0), None);
   }

   #[test]
   fn the_search_starts_right_before_the_date() {
      let at = MAY_31_2024 * ONE_DAY;
      assert_eq!(clock::made(before(at) + 1).cast_signed(), at);
      assert!(clock::made(before(at)).cast_signed() < at);
      assert_eq!(before(0), 0);
   }
}
