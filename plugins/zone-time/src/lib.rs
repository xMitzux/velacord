use std::cell::RefCell;

use velacord_sdk::{
   app,
   commands::{
      self,
      Branch,
      Call,
      Command,
      Field,
      Form,
      Given,
      Hint,
      Step,
      Takes,
   },
   screen,
};

const DAY_MS: i64 = 86_400_000;
const HOUR_MS: i64 = 3_600_000;
const MINUTE_MS: i64 = 60_000;
const MOST_SUGGESTIONS: usize = 25;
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
const WEEKDAYS: [&str; 7] = [
   "Sunday",
   "Monday",
   "Tuesday",
   "Wednesday",
   "Thursday",
   "Friday",
   "Saturday",
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Rule {
   Fixed,
   Europe,
   NorthAmerica,
   Israel,
   SouthAustralia,
   NewZealand,
}

struct Zone {
   name:     &'static str,
   standard: i32,
   rule:     Rule,
}

const fn zone(name: &'static str, standard: i32, rule: Rule) -> Zone {
   Zone {
      name,
      standard,
      rule,
   }
}

const ZONES: [Zone; 66] = [
   zone("UTC", 0, Rule::Fixed),
   zone("London", 0, Rule::Europe),
   zone("Dublin", 0, Rule::Europe),
   zone("Lisbon", 0, Rule::Europe),
   zone("Reykjavik", 0, Rule::Fixed),
   zone("Berlin", 60, Rule::Europe),
   zone("Paris", 60, Rule::Europe),
   zone("Madrid", 60, Rule::Europe),
   zone("Rome", 60, Rule::Europe),
   zone("Amsterdam", 60, Rule::Europe),
   zone("Brussels", 60, Rule::Europe),
   zone("Vienna", 60, Rule::Europe),
   zone("Zurich", 60, Rule::Europe),
   zone("Stockholm", 60, Rule::Europe),
   zone("Oslo", 60, Rule::Europe),
   zone("Copenhagen", 60, Rule::Europe),
   zone("Warsaw", 60, Rule::Europe),
   zone("Prague", 60, Rule::Europe),
   zone("Budapest", 60, Rule::Europe),
   zone("Belgrade", 60, Rule::Europe),
   zone("Lagos", 60, Rule::Fixed),
   zone("Athens", 120, Rule::Europe),
   zone("Helsinki", 120, Rule::Europe),
   zone("Kyiv", 120, Rule::Europe),
   zone("Bucharest", 120, Rule::Europe),
   zone("Sofia", 120, Rule::Europe),
   zone("Riga", 120, Rule::Europe),
   zone("Jerusalem", 120, Rule::Israel),
   zone("Johannesburg", 120, Rule::Fixed),
   zone("Istanbul", 180, Rule::Fixed),
   zone("Moscow", 180, Rule::Fixed),
   zone("Minsk", 180, Rule::Fixed),
   zone("Riyadh", 180, Rule::Fixed),
   zone("Nairobi", 180, Rule::Fixed),
   zone("Tehran", 210, Rule::Fixed),
   zone("Dubai", 240, Rule::Fixed),
   zone("Baku", 240, Rule::Fixed),
   zone("Karachi", 300, Rule::Fixed),
   zone("Tashkent", 300, Rule::Fixed),
   zone("Delhi", 330, Rule::Fixed),
   zone("Mumbai", 330, Rule::Fixed),
   zone("Kathmandu", 345, Rule::Fixed),
   zone("Dhaka", 360, Rule::Fixed),
   zone("Bangkok", 420, Rule::Fixed),
   zone("Jakarta", 420, Rule::Fixed),
   zone("Ho Chi Minh City", 420, Rule::Fixed),
   zone("Singapore", 480, Rule::Fixed),
   zone("Hong Kong", 480, Rule::Fixed),
   zone("Beijing", 480, Rule::Fixed),
   zone("Taipei", 480, Rule::Fixed),
   zone("Manila", 480, Rule::Fixed),
   zone("Perth", 480, Rule::Fixed),
   zone("Tokyo", 540, Rule::Fixed),
   zone("Seoul", 540, Rule::Fixed),
   zone("Adelaide", 570, Rule::SouthAustralia),
   zone("Brisbane", 600, Rule::Fixed),
   zone("Sydney", 600, Rule::SouthAustralia),
   zone("Melbourne", 600, Rule::SouthAustralia),
   zone("Auckland", 720, Rule::NewZealand),
   zone("Honolulu", -600, Rule::Fixed),
   zone("Anchorage", -540, Rule::NorthAmerica),
   zone("Los Angeles", -480, Rule::NorthAmerica),
   zone("Denver", -420, Rule::NorthAmerica),
   zone("Chicago", -360, Rule::NorthAmerica),
   zone("New York", -300, Rule::NorthAmerica),
   zone("Sao Paulo", -180, Rule::Fixed),
];

const MORE_ZONES: [Zone; 8] = [
   zone("Vancouver", -480, Rule::NorthAmerica),
   zone("Phoenix", -420, Rule::Fixed),
   zone("Mexico City", -360, Rule::Fixed),
   zone("Toronto", -300, Rule::NorthAmerica),
   zone("Bogota", -300, Rule::Fixed),
   zone("Halifax", -240, Rule::NorthAmerica),
   zone("Buenos Aires", -180, Rule::Fixed),
   zone("Darwin", 570, Rule::Fixed),
];

thread_local! {
   static COMMAND: RefCell<Option<Command>> = const { RefCell::new(None) };
}

fn all_zones() -> impl Iterator<Item = &'static Zone> {
   ZONES.iter().chain(MORE_ZONES.iter())
}

fn new_year(year: i64) -> i64 {
   let whole = year - 1;
   whole * 365 + whole.div_euclid(4) - whole.div_euclid(100) + whole.div_euclid(400) - 719_162
}

fn month_lengths(year: i64) -> [i64; 12] {
   let february = new_year(year + 1) - new_year(year) - 337;
   [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31]
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
   let before = usize::try_from(month - 1).unwrap_or(0);
   new_year(year) + month_lengths(year).iter().take(before).sum::<i64>() + day - 1
}

fn civil_from_days(days: i64) -> (i64, i64, i64) {
   let guess = 1970 + (days * 400).div_euclid(146_097);
   let year = guess + i64::from(new_year(guess + 1) <= days) - i64::from(new_year(guess) > days);
   let mut left = days - new_year(year);
   let mut month = 1;
   for length in month_lengths(year) {
      if left < length {
         break;
      }
      left -= length;
      month += 1;
   }
   (year, month, left + 1)
}

fn weekday(days: i64) -> i64 {
   (days + 4).rem_euclid(7)
}

fn days_in_month(year: i64, month: i64) -> i64 {
   let next = if month == 12 {
      days_from_civil(year + 1, 1, 1)
   } else {
      days_from_civil(year, month + 1, 1)
   };
   next - days_from_civil(year, month, 1)
}

fn last_sunday(year: i64, month: i64) -> i64 {
   let last = days_from_civil(year, month, days_in_month(year, month));
   last - weekday(last)
}

fn nth_sunday(year: i64, month: i64, nth: i64) -> i64 {
   let first = days_from_civil(year, month, 1);
   first + (7 - weekday(first)) % 7 + 7 * (nth - 1)
}

fn moment(day: i64, hour: i64, offset_minutes: i64) -> i64 {
   day * DAY_MS + hour * HOUR_MS - offset_minutes * MINUTE_MS
}

fn summer_time(rule: Rule, standard: i32, at: i64) -> bool {
   let year = civil_from_days(at.div_euclid(DAY_MS)).0;
   let standard = i64::from(standard);
   let summer = standard + 60;
   match rule {
      Rule::Fixed => false,
      Rule::Europe => {
         let start = moment(last_sunday(year, 3), 1, 0);
         let end = moment(last_sunday(year, 10), 1, 0);
         (start..end).contains(&at)
      },
      Rule::NorthAmerica => {
         let start = moment(nth_sunday(year, 3, 2), 2, standard);
         let end = moment(nth_sunday(year, 11, 1), 2, summer);
         (start..end).contains(&at)
      },
      Rule::Israel => {
         let start = moment(last_sunday(year, 3) - 2, 2, standard);
         let end = moment(last_sunday(year, 10), 2, summer);
         (start..end).contains(&at)
      },
      Rule::SouthAustralia => {
         let end = moment(nth_sunday(year, 4, 1), 3, summer);
         let start = moment(nth_sunday(year, 10, 1), 2, standard);
         at < end || at >= start
      },
      Rule::NewZealand => {
         let end = moment(nth_sunday(year, 4, 1), 3, summer);
         let start = moment(last_sunday(year, 9), 2, standard);
         at < end || at >= start
      },
   }
}

#[derive(Clone)]
enum Spot {
   Mine,
   Named(&'static Zone),
   Offset(i32),
}

impl Spot {
   fn offset_at(&self, at: i64) -> i32 {
      match self {
         Self::Mine => app::utc_offset(u64::try_from(at).unwrap_or(0)).unwrap_or(0) / 60,
         Self::Named(zone) => {
            zone.standard
               + if summer_time(zone.rule, zone.standard, at) {
                  60
               } else {
                  0
               }
         },
         Self::Offset(minutes) => *minutes,
      }
   }

   fn label(&self) -> String {
      match self {
         Self::Mine => "your time".to_owned(),
         Self::Named(zone) => zone.name.to_owned(),
         Self::Offset(minutes) => offset_label(*minutes),
      }
   }
}

fn offset_label(minutes: i32) -> String {
   if minutes == 0 {
      return "UTC".to_owned();
   }
   let sign = if minutes < 0 { '-' } else { '+' };
   let minutes = minutes.abs();
   if minutes % 60 == 0 {
      format!("UTC{sign}{}", minutes / 60)
   } else {
      format!("UTC{sign}{}:{:02}", minutes / 60, minutes % 60)
   }
}

fn squash(text: &str) -> String {
   text
      .chars()
      .filter(char::is_ascii_alphanumeric)
      .collect::<String>()
      .to_ascii_lowercase()
}

fn parse_offset(text: &str) -> Option<i32> {
   let lower = text.trim().to_ascii_lowercase();
   let rest = lower
      .strip_prefix("utc")
      .or_else(|| lower.strip_prefix("gmt"))?
      .trim();
   if rest.is_empty() {
      return Some(0);
   }
   let (sign, digits) = match rest.split_at(1) {
      ("+", digits) => (1, digits),
      ("-", digits) => (-1, digits),
      _ => return None,
   };
   let (hours, minutes) = match digits.split_once(':') {
      Some((hours, minutes)) => {
         (
            hours.trim().parse::<i32>().ok()?,
            minutes.trim().parse::<i32>().ok()?,
         )
      },
      None => (digits.trim().parse::<i32>().ok()?, 0),
   };
   (hours <= 14 && minutes < 60).then_some(sign * (hours * 60 + minutes))
}

fn find_zone(text: &str) -> Option<Spot> {
   let wanted = squash(text);
   if wanted.is_empty()
      || matches!(
         wanted.as_str(),
         "me" | "mine" | "local" | "yourtime" | "mytime"
      )
   {
      return Some(Spot::Mine);
   }
   if let Some(minutes) = parse_offset(text) {
      return Some(Spot::Offset(minutes));
   }
   all_zones()
      .find(|zone| squash(zone.name) == wanted)
      .or_else(|| all_zones().find(|zone| squash(zone.name).starts_with(&wanted)))
      .map(Spot::Named)
}

fn parse_time(text: &str) -> Option<(i64, i64, bool)> {
   let mut lower = text.trim().to_ascii_lowercase();
   let mut tomorrow = false;
   if let Some(rest) = lower.strip_prefix("tomorrow") {
      tomorrow = true;
      lower = rest.trim().to_owned();
   }
   match lower.as_str() {
      "noon" => return Some((12, 0, tomorrow)),
      "midnight" => return Some((0, 0, tomorrow)),
      _ => {},
   }
   let (body, half) = if let Some(body) = lower.strip_suffix("am") {
      (body.trim(), Some(false))
   } else if let Some(body) = lower.strip_suffix("pm") {
      (body.trim(), Some(true))
   } else {
      (lower.as_str(), None)
   };
   let (hours, minutes) = match body.split_once([':', '.', 'h']) {
      Some((hours, minutes)) => {
         let minutes = minutes.trim();
         (
            hours.trim().parse::<i64>().ok()?,
            if minutes.is_empty() {
               0
            } else {
               minutes.parse::<i64>().ok()?
            },
         )
      },
      None if body.len() == 4 && half.is_none() => {
         (body[..2].parse().ok()?, body[2..].parse().ok()?)
      },
      None => (body.parse::<i64>().ok()?, 0),
   };
   if minutes >= 60 {
      return None;
   }
   let hours = match half {
      Some(after_noon) => {
         if !(1..=12).contains(&hours) {
            return None;
         }
         (hours % 12) + if after_noon { 12 } else { 0 }
      },
      None if hours <= 24 => hours % 24,
      None => return None,
   };
   Some((hours, minutes, tomorrow))
}

fn clock(wall: i64) -> String {
   let ms = wall.rem_euclid(DAY_MS);
   format!("{:02}:{:02}", ms / HOUR_MS, ms / MINUTE_MS % 60)
}

fn day_text(wall: i64) -> String {
   let days = wall.div_euclid(DAY_MS);
   let (_, month, day) = civil_from_days(days);
   let weekday = WEEKDAYS[usize::try_from(weekday(days)).unwrap_or(0)];
   let month = MONTHS[usize::try_from(month - 1).unwrap_or(0)];
   format!("{weekday} {day} {month}")
}

fn difference(minutes: i32) -> String {
   if minutes == 0 {
      return "the same time as you".to_owned();
   }
   let way = if minutes > 0 { "ahead of" } else { "behind" };
   let minutes = minutes.abs();
   let hours = minutes / 60;
   let rest = minutes % 60;
   let amount = match (hours, rest) {
      (0, rest) => format!("{rest} minutes"),
      (1, 0) => "1 hour".to_owned(),
      (hours, 0) => format!("{hours} hours"),
      (hours, rest) => format!("{hours} h {rest} min"),
   };
   format!("{amount} {way} you")
}

fn day_shift(from_wall: i64, to_wall: i64) -> &'static str {
   match to_wall.div_euclid(DAY_MS) - from_wall.div_euclid(DAY_MS) {
      0 => "the same day",
      1 => "the next day",
      -1 => "the day before",
      shift if shift > 0 => "days later",
      _ => "days earlier",
   }
}

fn now_ms() -> i64 {
   i64::try_from(app::clock()).unwrap_or(0)
}

fn show_now(zone: &Spot) -> String {
   let at = now_ms();
   let offset = zone.offset_at(at);
   let wall = at + i64::from(offset) * MINUTE_MS;
   let mine = Spot::Mine.offset_at(at);
   format!(
      "In **{}** it is **{}**, {} ({}). That is {}.",
      zone.label(),
      clock(wall),
      day_text(wall),
      offset_label(offset),
      difference(offset - mine)
   )
}

fn convert(time: &str, from: &Spot, to: &Spot) -> Result<String, &'static str> {
   let (hours, minutes, tomorrow) =
      parse_time(time).ok_or("Write the time like 18:30, 6pm or tomorrow 9:00")?;
   let at = now_ms();
   let from_today =
      (at + i64::from(from.offset_at(at)) * MINUTE_MS).div_euclid(DAY_MS) + i64::from(tomorrow);
   let wall = from_today * DAY_MS + hours * HOUR_MS + minutes * MINUTE_MS;
   let guess = wall - i64::from(from.offset_at(wall)) * MINUTE_MS;
   let moment = wall - i64::from(from.offset_at(guess)) * MINUTE_MS;
   let to_wall = moment + i64::from(to.offset_at(moment)) * MINUTE_MS;
   let seconds = moment.div_euclid(1000);
   Ok(format!(
      "**{} {}** ({}) is **{} {}** ({}), {}.\nTimestamp that shows in everyone's own time: `<t:{seconds}:F>`",
      clock(wall),
      if matches!(from, Spot::Mine) {
         "your time".to_owned()
      } else {
         format!("in {}", from.label())
      },
      day_text(wall),
      clock(to_wall),
      if matches!(to, Spot::Mine) {
         "your time".to_owned()
      } else {
         format!("in {}", to.label())
      },
      day_text(to_wall),
      day_shift(wall, to_wall)
   ))
}

fn text_of(invocation: &Call, name: &str) -> Option<String> {
   invocation.given.iter().find_map(|argument| {
      match &argument.1 {
         Given::Text(text) if argument.0 == name => Some(text.trim().to_owned()),
         _ => None,
      }
   })
}

fn zone_option(name: &str, description: &str, required: bool) -> Field {
   Field {
      name: name.to_owned(),
      about: description.to_owned(),
      takes: Takes::Text,
      needed: required,
      hints: true,
      ..Default::default()
   }
}

fn shape() -> Form {
   Form::Branches(vec![
      Branch::Step(Step {
         name:   "now".to_owned(),
         about:  "Shows what time it is somewhere else".to_owned(),
         fields: vec![zone_option("zone", "A city or an offset like UTC+2", true)],
      }),
      Branch::Step(Step {
         name:   "convert".to_owned(),
         about:  "Converts a time from one place to another".to_owned(),
         fields: vec![
            Field {
               name: "time".to_owned(),
               about: "Like 18:30, 6pm or tomorrow 9:00".to_owned(),
               takes: Takes::Text,
               needed: true,
               longest: Some(40),
               ..Default::default()
            },
            zone_option("to", "The city or offset to convert to", true),
            zone_option(
               "from",
               "Where the time is from, your own time if left out",
               false,
            ),
         ],
      }),
   ])
}

struct ZoneTime;

#[velacord_sdk::plugin(
   description: "Tells you the time in other cities and converts times between time zones with /zonetime, summer time included",
   version: "1.0.1",
   author: "Velacord",
)]
impl Plugin for ZoneTime {
   async fn start() -> Result<(), String> {
      let command = commands::add(
         0u32,
         "zonetime",
         "Time in other cities and time zone conversion",
         None,
         &shape(),
      )
      .map_err(|err| format!("no /zonetime: {err:?}"))?;
      COMMAND.set(Some(command));
      Ok(())
   }

   async fn run(_tag: u32, invocation: Call) -> commands::Answer {
      match invocation.path.last().map(String::as_str) {
         Some("now") => {
            let typed = text_of(&invocation, "zone").unwrap_or_default();
            match find_zone(&typed) {
               Some(zone) => commands::Answer::Reply(show_now(&zone)),
               None => {
                  screen::toast(
                     "That place isn't in the list. Try a big city or an offset like UTC+2",
                  );
                  commands::Answer::Nothing
               },
            }
         },
         Some("convert") => {
            let time = text_of(&invocation, "time").unwrap_or_default();
            let to = find_zone(&text_of(&invocation, "to").unwrap_or_default());
            let from = match text_of(&invocation, "from") {
               Some(typed) => find_zone(&typed),
               None => Some(Spot::Mine),
            };
            let (Some(from), Some(to)) = (from, to) else {
               screen::toast(
                  "That place isn't in the list. Try a big city or an offset like UTC+2",
               );
               return commands::Answer::Nothing;
            };
            match convert(&time, &from, &to) {
               Ok(text) => commands::Answer::Reply(text),
               Err(reason) => {
                  screen::toast(reason);
                  commands::Answer::Nothing
               },
            }
         },
         _ => {
            screen::toast("Pick now or convert");
            commands::Answer::Nothing
         },
      }
   }

   async fn hints(_tag: u32, _call: Call, _field: String, typed: String) -> Vec<Hint> {
      let wanted = squash(&typed);
      let at = now_ms();
      let mut found = Vec::new();
      if wanted.is_empty() || "yourtime".starts_with(&wanted) {
         found.push(Hint {
            label: "Your time".to_owned(),
            value: "local".to_owned(),
         });
      }
      found.extend(
         all_zones()
            .filter(|zone| squash(zone.name).contains(&wanted))
            .map(|zone| {
               let offset = Spot::Named(zone).offset_at(at);
               Hint {
                  label: format!("{} ({})", zone.name, offset_label(offset)),
                  value: zone.name.to_owned(),
               }
            }),
      );
      found.truncate(MOST_SUGGESTIONS);
      found
   }
}
