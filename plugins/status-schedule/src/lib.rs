use std::cell::{
   Cell,
   RefCell,
};

use velacord::plugin::{
   discord::get,
   discord_write::{
      Write,
      WriteMethod,
      send,
   },
   host::{
      defer,
      local_offset,
      now,
      sleep,
   },
   json::Value,
   log::{
      Level,
      write,
   },
   storage,
   ui::toast,
};

const SETTINGS_PATH: &str = "/users/@me/settings-proto/1";
const STATUS_FIELD: u64 = 11;
const RECORD_KEY: &str = "applied";
const CHECK_MS: u32 = 30_000;
const DAY_MINUTES: i64 = 1440;
const MINUTE_MS: i64 = 60_000;
const SETTLE_MS: u32 = 1500;
const RESTORE_TRIES: u32 = 10;
const LOOP: u32 = 1;
const CHECK_NOW: u32 = 2;
const SETTLE: u32 = 3;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Choice)]
enum Target {
   #[choice(value = "dnd", label = "Do not disturb")]
   Dnd,
   #[choice(value = "invisible", label = "Invisible")]
   Invisible,
   #[choice(value = "idle", label = "Idle")]
   Idle,
}

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "range1",
      title = "Time range 1",
      description = "From when to when, in 24-hour time, like 23:00-07:00. Leave empty to skip",
      default = ""
   )]
   range1:  String,
   #[setting(
      key = "status1",
      title = "Status for range 1",
      description = "The status you get during time range 1",
      default = Target::Dnd
   )]
   status1: Target,
   #[setting(
      key = "range2",
      title = "Time range 2",
      description = "Another time range, like 13:00-14:00. Leave empty to skip",
      default = ""
   )]
   range2:  String,
   #[setting(
      key = "status2",
      title = "Status for range 2",
      description = "The status you get during time range 2",
      default = Target::Dnd
   )]
   status2: Target,
   #[setting(
      key = "range3",
      title = "Time range 3",
      description = "One more time range. Leave empty to skip",
      default = ""
   )]
   range3:  String,
   #[setting(
      key = "status3",
      title = "Status for range 3",
      description = "The status you get during time range 3",
      default = Target::Dnd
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

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn decode_base64(text: &str) -> Option<Vec<u8>> {
   let mut out = Vec::with_capacity(text.len() * 3 / 4);
   let mut buffer = 0u32;
   let mut bits = 0;
   for byte in text.bytes() {
      if byte == b'=' {
         break;
      }
      let value = match byte {
         b'A'..=b'Z' => byte - b'A',
         b'a'..=b'z' => byte - b'a' + 26,
         b'0'..=b'9' => byte - b'0' + 52,
         b'+' | b'-' => 62,
         b'/' | b'_' => 63,
         b'\n' | b'\r' | b' ' => continue,
         _ => return None,
      };
      buffer = (buffer << 6) | u32::from(value);
      bits += 6;
      if bits >= 8 {
         bits -= 8;
         out.push(u8::try_from((buffer >> bits) & 0xFF).ok()?);
      }
   }
   Some(out)
}

fn encode_base64(bytes: &[u8]) -> String {
   let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
   for chunk in bytes.chunks(3) {
      let joined = chunk
         .iter()
         .enumerate()
         .fold(0u32, |acc, (at, byte)| acc | (u32::from(*byte) << (16 - 8 * at)));
      for at in 0..4 {
         if at <= chunk.len() {
            let index = (joined >> (18 - 6 * at)) & 0x3F;
            out.push(char::from(ALPHABET[index as usize]));
         } else {
            out.push('=');
         }
      }
   }
   out
}

fn varint(bytes: &[u8], at: &mut usize) -> Option<u64> {
   let mut value = 0u64;
   for shift in (0..64).step_by(7) {
      let byte = *bytes.get(*at)?;
      *at += 1;
      value |= u64::from(byte & 0x7F) << shift;
      if byte & 0x80 == 0 {
         return Some(value);
      }
   }
   None
}

fn field(bytes: &[u8], wanted: u64) -> Option<Option<&[u8]>> {
   let mut at = 0;
   let mut found = None;
   while at < bytes.len() {
      let key = varint(bytes, &mut at)?;
      let (number, wire) = (key >> 3, key & 7);
      match wire {
         0 => {
            varint(bytes, &mut at)?;
         },
         1 => at += 8,
         2 => {
            let length = usize::try_from(varint(bytes, &mut at)?).ok()?;
            let end = at.checked_add(length)?;
            let body = bytes.get(at..end)?;
            if number == wanted {
               found = Some(body);
            }
            at = end;
         },
         5 => at += 4,
         _ => return None,
      }
   }
   Some(found)
}

fn status_in(proto: &str) -> Option<Option<String>> {
   let bytes = decode_base64(proto)?;
   let Some(settings) = field(&bytes, STATUS_FIELD)? else {
      return Some(None);
   };
   let Some(wrapper) = field(settings, 1)? else {
      return Some(None);
   };
   let Some(text) = field(wrapper, 1)? else {
      return Some(None);
   };
   Some(Some(String::from_utf8_lossy(text).into_owned()))
}

fn push_varint(out: &mut Vec<u8>, mut value: u64) {
   loop {
      let byte = u8::try_from(value & 0x7F).unwrap_or(0);
      value >>= 7;
      if value == 0 {
         out.push(byte);
         return;
      }
      out.push(byte | 0x80);
   }
}

fn length_delimited(number: u64, body: &[u8]) -> Vec<u8> {
   let mut out = Vec::with_capacity(body.len() + 4);
   push_varint(&mut out, (number << 3) | 2);
   push_varint(&mut out, body.len() as u64);
   out.extend_from_slice(body);
   out
}

fn status_proto(status: &str) -> String {
   let wrapper = length_delimited(1, status.as_bytes());
   let settings = length_delimited(1, &wrapper);
   encode_base64(&length_delimited(STATUS_FIELD, &settings))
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
         status: target.as_str(),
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
   let offset = i64::from(local_offset(at).unwrap_or(0)) * 1000;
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
   storage::get(RECORD_KEY).and_then(|text| Record::parse(&text))
}

fn save_record(record: Option<&Record>) {
   match record {
      Some(record) => {
         if let Err(err) = storage::set(RECORD_KEY, &record.to_json()) {
            write(Level::Warn, &format!("status-schedule: saving failed: {}", err.name()));
         }
      },
      None => storage::delete(RECORD_KEY),
   }
}

async fn current_status() -> Option<String> {
   match get(SETTINGS_PATH.to_owned()).await {
      Ok(response) if (200..300).contains(&response.status) => {
         let found = Value::parse(&response.body)
            .and_then(|body| body.get("settings"))
            .and_then(|proto| proto.text())
            .and_then(|proto| status_in(&proto))?;
         Some(found.unwrap_or_else(|| "online".to_owned()))
      },
      Ok(response) => {
         write(Level::Warn, &format!("status-schedule: reading status HTTP {}", response.status));
         None
      },
      Err(err) => {
         write(Level::Warn, &format!("status-schedule: reading status {err:?}"));
         None
      },
   }
}

async fn set_status(status: &str) -> bool {
   let body = format!("{{\"settings\":\"{}\"}}", status_proto(status));
   let result = send(Write {
      method: WriteMethod::Patch,
      path:   SETTINGS_PATH.to_owned(),
      body:   Some(body),
   })
   .await;
   match result {
      Ok(response) if (200..300).contains(&response.status) => true,
      Ok(response) => {
         write(Level::Warn, &format!("status-schedule: HTTP {}", response.status));
         false
      },
      Err(err) => {
         write(Level::Warn, &format!("status-schedule: {err:?}"));
         false
      },
   }
}

fn restore_failed() -> bool {
   let fails = RESTORE_FAILS.get() + 1;
   RESTORE_FAILS.set(fails);
   if fails == 1 {
      toast("Couldn't set your status back after the schedule. Trying again");
   }
   if fails >= RESTORE_TRIES {
      RESTORE_FAILS.set(0);
      toast("Couldn't set your status back. Please change it yourself");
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
      toast(&format!("Status set back to {}", label(&record.previous)));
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
      toast(&format!("Status set to {} until {until}", label(range.status)));
   } else {
      toast("Couldn't change your status for the schedule");
      record.previous = String::new();
      save_record(Some(&record));
   }
}

async fn check() {
   if BUSY.replace(true) {
      return;
   }
   let at = now();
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
   sleep(SETTLE_MS).await;
   if EDITS.get() != edit {
      return;
   }
   let options = Options::load();
   let wrong = [&options.range1, &options.range2, &options.range3]
      .into_iter()
      .any(|text| !text.trim().is_empty() && parse_range(text).is_none());
   if wrong {
      toast("Use a time range like 23:00-07:00");
   } else {
      toast("Saved. Status schedule updated");
   }
   check().await;
}

struct StatusSchedule;

#[velacord_sdk::plugin(
   settings: Options,
   grants: [discord_write],
   description: "Sets your status on a schedule, like Do not disturb from 23:00 to 07:00, and sets it back afterwards",
   warning: "Changes your Discord status by itself at the times you set",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for StatusSchedule {
   async fn init() -> Result<(), String> {
      RANGES.set(Some(ranges_from(&Options::load())));
      defer(LOOP, 0);
      Ok(())
   }

   async fn deferred(tag: u32, id: u64) {
      match tag {
         LOOP => {
            loop {
               check().await;
               sleep(CHECK_MS).await;
            }
         },
         CHECK_NOW => check().await,
         SETTLE => settle(id).await,
         _ => {},
      }
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      RANGES.set(Some(ranges_from(&options)));
      let edit = EDITS.get() + 1;
      EDITS.set(edit);
      defer(SETTLE, edit);
   }
}
