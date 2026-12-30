use velacord_sdk::{
   app,
   clock::Moment,
   store,
};

use crate::lists::Kind;

const HISTORY: &str = "history:";
const MOST_ENTRIES: usize = 50;
#[derive(velacord_sdk::FromJson, velacord_sdk::ToJson)]
pub struct Note {
   #[json(usual)]
   pub at:      u64,
   #[json(usual)]
   pub kind:    String,
   pub name:    String,
   #[json(usual)]
   pub offline: bool,
}

fn stamp(at: u64, offset: i32) -> String {
   let moment = Moment::at(at, offset);
   let date = moment.date();
   format!(
      "{} {}, {}, {}",
      &date.month_name()[..3],
      date.day,
      date.year,
      moment.time()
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
      let offset = app::utc_offset(self.at).unwrap_or(0);
      let noticed = if self.offline {
         ", noticed at start"
      } else {
         ""
      };
      format!(
         "{kind} \u{b7} {}{noticed}. Press to copy the name",
         stamp(self.at, offset)
      )
   }
}

pub fn load(me: u64) -> Vec<Note> {
   store::load(&format!("{HISTORY}{me}")).unwrap_or_default()
}

pub fn add(me: u64, note: Note) {
   let mut notes = load(me);
   notes.insert(0, note);
   notes.truncate(MOST_ENTRIES);
   if let Err(err) = store::save(&format!("{HISTORY}{me}"), &notes) {
      app::warn(&format!("the history can't be saved: {}", err.name()));
   }
}

pub fn clear(me: u64) {
   store::forget(&format!("{HISTORY}{me}"));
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
