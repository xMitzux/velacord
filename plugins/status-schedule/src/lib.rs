use velacord_sdk::{
   app,
   clock::Moment,
   screen,
   status,
   status::{
      Custom,
      Outcome,
   },
   store,
};

const RECORD_KEY: &str = "applied";
const CHECK_MS: u32 = 30_000;
const DAY_MINUTES: i64 = 1440;
const ONE_MINUTE: i64 = 60_000;
const CALM_DOWN: u32 = 1500;
const RESTORE_TRIES: u32 = 10;
const LOOP: u32 = 1;
const LOOK_NOW: u32 = 2;
const SETTLE: u32 = 3;

velacord_sdk::options! {
   range1 = line,
      "Time range 1",
      "From when to when, in 24-hour time, like 23:00-07:00. Leave empty to skip";

   status1 = one_of Target {
      *Dnd "Do not disturb",
      Invisible "Invisible",
      Idle "Idle",
   },
      "Status for range 1",
      "The status you get during time range 1";

   range2 = line,
      "Time range 2",
      "Another time range, like 13:00-14:00. Leave empty to skip";

   status2 = one_of(Target::Dnd),
      "Status for range 2",
      "The status you get during time range 2";

   range3 = line,
      "Time range 3",
      "One more time range. Leave empty to skip";

   status3 = one_of(Target::Dnd),
      "Status for range 3",
      "The status you get during time range 3";
}

#[derive(Clone)]
struct Range {
   text:   String,
   start:  i64,
   end:    i64,
   status: &'static str,
}

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Record {
   range:    String,
   applied:  String,
   previous: String,
   ends_at:  u64,
}

velacord_sdk::memory! {
   RANGES: Option<Vec<Range>>;
   BUSY: Cell<bool>;
   EDITS: Cell<u64>;
   RESTORE_FAILS: Cell<u32>;
}

fn minute_of(text: &str) -> Option<i64> {
   let (hours, minutes) = text.trim().split_once(':')?;
   let hours = hours.trim().parse::<i64>().ok()?;
   let minutes = minutes.trim().parse::<i64>().ok()?;
   ((0..=24).contains(&hours) && (0..60).contains(&minutes) && hours * 60 + minutes <= DAY_MINUTES)
      .then_some((hours * 60 + minutes) % DAY_MINUTES)
}

fn parse_range(text: &str) -> Option<(i64, i64)> {
   let cleaned = text.trim().replace(['\u{2013}', '\u{2014}'], "-");
   let (from, to) = cleaned.split_once('-')?;
   let (start, end) = (minute_of(from)?, minute_of(to)?);
   (start != end).then_some((start, end))
}

fn clock(minute: i64) -> String {
   format!("{:02}:{:02}", minute / 60, minute % 60)
}

fn ranges_from(options: &Options) -> Vec<Range> {
   [
      (&options.range1, options.status1),
      (&options.range2, options.status2),
      (&options.range3, options.status3),
   ]
   .into_iter()
   .filter_map(|(text, target)| {
      let (start, end) = parse_range(text)?;
      Some(Range {
         text: format!("{}-{}", clock(start), clock(end)),
         start,
         end,
         status: target.name(),
      })
   })
   .collect()
}

fn ranges() -> Vec<Range> {
   RANGES.with_borrow_mut(|cached| {
      cached
         .get_or_insert_with(|| ranges_from(&Options::load()))
         .clone()
   })
}

fn local_minute(at: u64) -> i64 {
   Moment::here(at).minute_of_day()
}

fn inside(range: &Range, minute: i64) -> bool {
   if range.start < range.end {
      minute >= range.start && minute < range.end
   } else {
      minute >= range.start || minute < range.end
   }
}

fn ends_at(range: &Range, at: u64) -> u64 {
   let minute = local_minute(at);
   let left = (range.end - minute).rem_euclid(DAY_MINUTES);
   let left_ms = u64::try_from(left * ONE_MINUTE).unwrap_or(0);
   let into_minute = at % 60_000;
   at.saturating_add(left_ms).saturating_sub(into_minute)
}

fn load_record() -> Option<Record> {
   store::load::<Record>(RECORD_KEY)
}

fn save_record(record: Option<&Record>) {
   match record {
      Some(record) => {
         if let Err(err) = store::save(RECORD_KEY, &record) {
            app::warn(&format!("status-schedule: saving failed: {}", err.name()));
         }
      },
      None => store::forget(RECORD_KEY),
   }
}

async fn use_status(status: &str) -> bool {
   status::set(status, |_| Custom::Keep, |_| true).await == Outcome::Set
}

fn restore_failed() -> bool {
   let fails = RESTORE_FAILS.get() + 1;
   RESTORE_FAILS.set(fails);
   if fails == 1 {
      screen::toast("Couldn't set your status back after the schedule. Trying again");
   }
   if fails >= RESTORE_TRIES {
      RESTORE_FAILS.set(0);
      screen::toast("Couldn't set your status back. Please change it yourself");
      return true;
   }
   false
}

async fn finish(record: &Record) -> bool {
   if record.previous.is_empty() {
      return true;
   }
   let Some(current) = status::current().await else {
      return restore_failed();
   };
   if current != record.applied {
      RESTORE_FAILS.set(0);
      return true;
   }
   if use_status(&record.previous).await {
      RESTORE_FAILS.set(0);
      screen::toast(&format!(
         "Status set back to {}",
         status::label(&record.previous)
      ));
      true
   } else {
      restore_failed()
   }
}

async fn begin(range: &Range, at: u64) {
   let Some(current) = status::current().await else {
      return;
   };
   let until = clock(range.end);
   let mut record = Record {
      range:    range.text.clone(),
      applied:  range.status.to_owned(),
      previous: String::new(),
      ends_at:  ends_at(range, at),
   };
   if current == range.status {
      save_record(Some(&record));
      return;
   }
   if use_status(range.status).await {
      record.previous = current;
      save_record(Some(&record));
      screen::toast(&format!(
         "Status set to {} until {until}",
         status::label(range.status)
      ));
   } else {
      screen::toast("Couldn't change your status for the schedule");
      record.previous = String::new();
      save_record(Some(&record));
   }
}

async fn check() {
   if BUSY.replace(true) {
      return;
   }
   let at = app::clock();
   let minute = local_minute(at);
   let active = ranges().into_iter().find(|range| inside(range, minute));
   let record = load_record();
   if let Some(record) = &record {
      let same = active
         .as_ref()
         .filter(|range| range.text == record.range && range.status == record.applied);
      if let Some(range) = same {
         if at >= record.ends_at {
            let mut renewed = record.clone();
            renewed.ends_at = ends_at(range, at);
            save_record(Some(&renewed));
         }
         BUSY.set(false);
         return;
      }
      if finish(record).await {
         save_record(None);
      } else {
         BUSY.set(false);
         return;
      }
   }
   if let Some(range) = active {
      begin(&range, at).await;
   }
   BUSY.set(false);
}

async fn settle(edit: u64) {
   app::sleep(CALM_DOWN).await;
   if EDITS.get() != edit {
      return;
   }
   let options = Options::load();
   let wrong = [&options.range1, &options.range2, &options.range3]
      .into_iter()
      .any(|text| !text.trim().is_empty() && parse_range(text).is_none());
   if wrong {
      screen::toast("Use a time range like 23:00-07:00");
   } else {
      screen::toast("Saved. Status schedule updated");
   }
   check().await;
}

struct StatusSchedule;

#[velacord_sdk::plugin(
   options: Options,
   description: "Sets your status on a schedule, like Do not disturb from 23:00 to 07:00, and sets it back afterwards",
   warning: "Changes your Discord status by itself at the times you set",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for StatusSchedule {
   async fn start() -> Result<(), String> {
      RANGES.set(Some(ranges_from(&Options::load())));
      app::later(LOOP, 0);
      Ok(())
   }

   async fn later(tag: u32, id: u64) {
      match tag {
         LOOP => {
            loop {
               check().await;
               app::sleep(CHECK_MS).await;
            }
         },
         LOOK_NOW => check().await,
         SETTLE => settle(id).await,
         _ => {},
      }
   }

   async fn changed(_key: OptionsKey, options: Options) {
      RANGES.set(Some(ranges_from(&options)));
      let edit = EDITS.get() + 1;
      EDITS.set(edit);
      app::later(SETTLE, edit);
   }
}
