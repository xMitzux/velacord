use crate::{
   FromJson,
   ToJson,
   lists::Kind,
   velacord::plugin::{
      host::local_offset,
      json::Value,
      log::{
         Level,
         write,
      },
      storage,
   },
};

const HISTORY: &str = "history:";
const MOST_ENTRIES: usize = 50;
const DAY: i64 = 86_400;
const MONTHS: [&str; 12] = [
   "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

#[derive(velacord_sdk::FromJson, velacord_sdk::ToJson)]
pub struct Note {
   #[json(default)]
   pub at:      u64,
   #[json(default)]
   pub kind:    String,
   pub name:    String,
   #[json(default)]
   pub offline: bool,
}

fn date(days: i64) -> (i64, usize, i64) {
   let shifted = days + 719_468;
   let era = shifted.div_euclid(146_097);
   let day_of_era = shifted.rem_euclid(146_097);
   let year_of_era =
      (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
   let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
   let from_march = (5 * day_of_year + 2) / 153;
   let day = day_of_year - (153 * from_march + 2) / 5 + 1;
   let month = (from_march + 2) % 12;
   let year = era * 400 + year_of_era + i64::from(month < 2);
   (year, usize::try_from(month).unwrap_or(0), day)
}

fn stamp(at: u64, offset: i64) -> String {
   let seconds = i64::try_from(at / 1000).unwrap_or(0) + offset;
   let (year, month, day) = date(seconds.div_euclid(DAY));
   let minutes = seconds.rem_euclid(DAY) / 60;
   format!(
      "{} {day}, {year}, {:02}:{:02}",
      MONTHS[month],
      minutes / 60,
      minutes % 60
   )
}

impl Note {
   pub fn new(kind: Kind, name: &str, at: u64, offline: bool) -> Self {
      Self {
         at,
         kind: kind.word().to_owned(),
         name: name.to_owned(),
         offline,
      }
   }

   pub fn describe(&self) -> String {
      let kind = match self.kind.as_str() {
         "Request" => "Friend request",
         other => other,
      };
      let offset = local_offset(self.at).map_or(0, i64::from);
      let noticed = if self.offline { ", noticed at start" } else { "" };
      format!("{kind} \u{b7} {}{noticed}. Press to copy the name", stamp(self.at, offset))
   }
}

pub fn load(me: u64) -> Vec<Note> {
   storage::get(&format!("{HISTORY}{me}"))
      .and_then(|saved| Vec::<Note>::from_json(Value::parse(&saved)?))
      .unwrap_or_default()
}

pub fn add(me: u64, note: Note) {
   let mut notes = load(me);
   notes.insert(0, note);
   notes.truncate(MOST_ENTRIES);
   if let Err(err) = storage::set(&format!("{HISTORY}{me}"), &notes.to_json()) {
      write(
         Level::Warn,
         &format!("the history can't be saved: {}", err.name()),
      );
   }
}

pub fn clear(me: u64) {
   storage::delete(&format!("{HISTORY}{me}"));
}

#[cfg(test)]
mod tests {
   use super::stamp;

   #[test]
   fn stamps_read_like_a_calendar() {
      assert_eq!(stamp(0, 0), "Jan 1, 1970, 00:00");
      assert_eq!(stamp(951_782_400_000, 0), "Feb 29, 2000, 00:00");
      assert_eq!(stamp(951_868_800_000, -60), "Feb 29, 2000, 23:59");
      assert_eq!(stamp(1_798_758_000_000, 3_600), "Jan 1, 2027, 00:00");
   }
}
