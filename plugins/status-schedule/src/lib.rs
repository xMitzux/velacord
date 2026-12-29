use std::cell::{
   Cell,
   RefCell,
};

use velacord_sdk::{
   app,
   rest::{
      self,
      Method,
   },
   screen,
   status::{
      TRIES,
      change,
      retry_after,
      status_in,
   },
   store,
};

const SETTINGS_PATH: &str = "/users/@me/settings-proto/1";
const RECORD_KEY: &str = "applied";
const CHECK_MS: u32 = 30_000;
const DAY_MINUTES: i64 = 1440;
const MINUTE_MS: i64 = 60_000;
const SETTLE_MS: u32 = 1500;
const RESTORE_TRIES: u32 = 10;
const LOOP: u32 = 1;
const CHECK_NOW: u32 = 2;
const SETTLE: u32 = 3;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Offers)]
enum Target {
   #[offer(value = "dnd", label = "Do not disturb")]
   Dnd,
   #[offer(value = "invisible", label = "Invisible")]
   Invisible,
   #[offer(value = "idle", label = "Idle")]
   Idle,
}

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "range1",
      title = "Time range 1",
      about = "From when to when, in 24-hour time, like 23:00-07:00. Leave empty to skip",
      usual = ""
   )]
   range1:  String,
   #[option(
      key = "status1",
      title = "Status for range 1",
      about = "The status you get during time range 1",
      usual = Target::Dnd
   )]
   status1: Target,
   #[option(
      key = "range2",
      title = "Time range 2",
      about = "Another time range, like 13:00-14:00. Leave empty to skip",
      usual = ""
   )]
   range2:  String,
   #[option(
      key = "status2",
      title = "Status for range 2",
      about = "The status you get during time range 2",
      usual = Target::Dnd
   )]
   status2: Target,
   #[option(
      key = "range3",
      title = "Time range 3",
      about = "One more time range. Leave empty to skip",
      usual = ""
   )]
   range3:  String,
   #[option(
      key = "status3",
      title = "Status for range 3",
      about = "The status you get during time range 3",
      usual = Target::Dnd
   )]
   status3: Target,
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

thread_local! {
   static RANGES: RefCell<Option<Vec<Range>>> = const { RefCell::new(None) };
   static BUSY: Cell<bool> = const { Cell::new(false) };
   static EDITS: Cell<u64> = const { Cell::new(0) };
   static RESTORE_FAILS: Cell<u32> = const { Cell::new(0) };
}

fn label(status: &str) -> &str {
   match status {
      "dnd" => "Do not disturb",
      "idle" => "Idle",
      "invisible" => "Invisible",
      "online" => "Online",
      other => other,
   }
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
   let offset = i64::from(app::utc_offset(at).unwrap_or(0)) * 1000;
   let local = i64::try_from(at).unwrap_or(0).saturating_add(offset);
   local.div_euclid(MINUTE_MS).rem_euclid(DAY_MINUTES)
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
   let left_ms = u64::try_from(left * MINUTE_MS).unwrap_or(0);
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

async fn current_settings() -> Option<String> {
   match rest::get(SETTINGS_PATH.to_owned()).await {
      Ok(response) if (200..300).contains(&response.status) => {
         response.body.tree()?.at("settings")?.as_text()
      },
      Ok(response) => {
         app::warn(&format!(
            "status-schedule: reading status HTTP {}",
            response.status
         ));
         None
      },
      Err(err) => {
         app::warn(&format!("status-schedule: reading status {err:?}"));
         None
      },
   }
}

async fn current_status() -> Option<String> {
   Some(status_in(&current_settings().await?)?.unwrap_or_else(|| "online".to_owned()))
}

async fn set_status(status: &str) -> bool {
   let account = app::me();
   for _ in 0..TRIES {
      let Some(body) = current_settings()
         .await
         .and_then(|settings| change(&settings, status, None, app::clock()))
      else {
         app::warn("status-schedule: the current settings could not be read, status left alone");
         return false;
      };
      if app::me() != account {
         return false;
      }
      let result = rest::send(Method::Patch, SETTINGS_PATH.to_owned(), Some(body)).await;
      match result {
         Ok(response) if (200..300).contains(&response.status) => return true,
         Ok(response) if response.status == 429 => {
            app::sleep(retry_after(&response.body.text())).await
         },
         Ok(response) => {
            app::warn(&format!("status-schedule: HTTP {}", response.status));
            return false;
         },
         Err(err) => {
            app::warn(&format!("status-schedule: {err:?}"));
            return false;
         },
      }
   }
   app::warn("status-schedule: Discord kept asking to wait");
   false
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
   let Some(current) = current_status().await else {
      return restore_failed();
   };
   if current != record.applied {
      RESTORE_FAILS.set(0);
      return true;
   }
   if set_status(&record.previous).await {
      RESTORE_FAILS.set(0);
      screen::toast(&format!("Status set back to {}", label(&record.previous)));
      true
   } else {
      restore_failed()
   }
}

async fn begin(range: &Range, at: u64) {
   let Some(current) = current_status().await else {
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
   if set_status(range.status).await {
      record.previous = current;
      save_record(Some(&record));
      screen::toast(&format!(
         "Status set to {} until {until}",
         label(range.status)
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
   app::sleep(SETTLE_MS).await;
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
         CHECK_NOW => check().await,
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
