#[cfg(feature = "sqlite")] use std::time::Duration;
use std::{
   fs,
   path::{
      Path,
      PathBuf,
   },
   sync::{
      Mutex,
      PoisonError,
   },
};

#[cfg(feature = "sqlite")]
use rusqlite::{
   Connection,
   config::DbConfig,
   OpenFlags,
   params_from_iter,
   types::ValueRef,
};
use serde::{
   Serialize,
   Serializer,
   ser::{
      SerializeMap,
      SerializeSeq,
   },
};

pub const ROW_LIMIT: usize = 10_000;

#[derive(Serialize)]
#[serde(untagged)]
pub enum Cell {
   Null,
   Integer(i64),
   Float(f64),
   Text(String),
   Blob(Vec<u8>),
}

impl Cell {
   #[must_use]
   pub fn text(&self) -> Option<&str> {
      match self {
         Self::Text(text) => Some(text),
         Self::Blob(bytes) => str::from_utf8(bytes).ok(),
         Self::Null | Self::Integer(_) | Self::Float(_) => None,
      }
   }
}

pub struct Rows {
   pub columns: Vec<String>,
   pub rows:    Vec<Vec<Cell>>,
}

impl Rows {
   #[must_use]
   pub fn first(&self, column: &str) -> Option<&Cell> {
      let at = self.columns.iter().position(|name| name == column)?;
      self.rows.first()?.get(at)
   }
}

impl Serialize for Rows {
   fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
      struct Row<'a>(&'a [String], &'a [Cell]);

      impl Serialize for Row<'_> {
         fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            let mut map = serializer.serialize_map(Some(self.0.len()))?;
            for (name, cell) in self.0.iter().zip(self.1) {
               map.serialize_entry(name, cell)?;
            }
            map.end()
         }
      }

      let mut seq = serializer.serialize_seq(Some(self.rows.len()))?;
      for row in &self.rows {
         seq.serialize_element(&Row(&self.columns, row))?;
      }
      seq.end()
   }
}

#[derive(Debug, flub::Error)]
pub enum StoreError {
   #[error("no Phoenix store under {dir}")]
   Missing { dir: PathBuf },
   #[error("{message}")]
   Sql { message: String },
   #[error("phoenix has not started")]
   NotStarted,
   #[error(transparent)]
   Backend(Box<dyn std::error::Error + Send + Sync>),
}

pub fn database(files: &Path) -> Result<PathBuf, StoreError> {
   let front = match crate::platform().map(|platform| platform.front_account()) {
      Some(crate::account::FrontAccount::User(id)) => Some(id),
      _ => None,
   };
   database_of(files, front)
}

fn database_of(files: &Path, front: Option<u64>) -> Result<PathBuf, StoreError> {
   let dir = files.join("store");
   let cache = |id: &str| Some(dir.join(id).join("cache.sqlite")).filter(|path| path.is_file());
   if let Some(path) = front.and_then(|id| cache(&id.to_string())) {
      return Ok(path);
   }
   if let Some(path) = main_account(files).and_then(|id| cache(&id)) {
      return Ok(path);
   }
   fs::read_dir(&dir)
      .into_iter()
      .flatten()
      .filter_map(Result::ok)
      .map(|entry| entry.path().join("cache.sqlite"))
      .filter_map(|path| Some((fs::metadata(&path).ok()?.modified().ok()?, path)))
      .max()
      .map(|(_, path)| path)
      .ok_or(StoreError::Missing { dir })
}

#[must_use]
pub fn accounts(files: &Path) -> Vec<u64> {
   fs::read_dir(files.join("store"))
      .into_iter()
      .flatten()
      .filter_map(Result::ok)
      .filter_map(|entry| entry.file_name().to_str()?.parse().ok())
      .collect()
}

#[must_use]
pub fn main_account(files: &Path) -> Option<String> {
   #[derive(serde::Deserialize)]
   struct Prefs {
      #[serde(rename = "desktop.main_account")]
      main_account: Option<String>,
   }
   let prefs: Prefs =
      serde_json::from_slice(&fs::read(files.join("device_prefs.json")).ok()?).ok()?;
   prefs
      .main_account
      .filter(|id| !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit()))
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Microphone {
   pub device:       Option<String>,
   pub push_to_talk: bool,
}

#[must_use]
pub fn microphone(files: &Path) -> Option<Microphone> {
   #[derive(serde::Deserialize)]
   struct Prefs {
      #[serde(rename = "libdiscord.voice.preferences")]
      voice: Option<String>,
   }
   #[derive(serde::Deserialize)]
   struct Voice {
      input_device: Option<String>,
      input_mode:   Option<Mode>,
   }
   #[derive(serde::Deserialize)]
   struct Mode {
      push_to_talk: Option<bool>,
   }
   let prefs: Prefs =
      serde_json::from_slice(&fs::read(files.join("device_prefs.json")).ok()?).ok()?;
   let voice: Voice = serde_json::from_str(&prefs.voice?).ok()?;
   Some(Microphone {
      device:       voice.input_device.filter(|id| id.starts_with('{')),
      push_to_talk: voice
         .input_mode
         .and_then(|mode| mode.push_to_talk)
         .unwrap_or(false),
   })
}

pub fn meta(database: &Path, key: &str) -> Result<Option<String>, StoreError> {
   let rows = query(
      database,
      "SELECT v FROM meta WHERE k = ?",
      &[key.to_owned()],
   )?;
   Ok(rows.first("v").and_then(Cell::text).map(str::to_owned))
}

#[must_use]
pub fn current_user(files: &Path) -> Option<u64> {
   #[derive(serde::Deserialize)]
   struct Me {
      id: serde_json::Value,
   }

   static KNOWN: Mutex<Option<(PathBuf, u64)>> = Mutex::new(None);
   let database = database(files).ok()?;
   let known = KNOWN
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .as_ref()
      .filter(|(path, _)| *path == database)
      .map(|&(_, id)| id);
   if known.is_some() {
      return known;
   }
   let id = match serde_json::from_str::<Me>(&meta(&database, "me").ok()??).ok()?.id {
      serde_json::Value::String(text) => text.parse().ok()?,
      other => other.as_u64()?,
   };
   *KNOWN.lock().unwrap_or_else(PoisonError::into_inner) = Some((database, id));
   Some(id)
}

#[must_use]
pub fn channel_guild(files: &Path, channel: u64) -> Option<u64> {
   let rows = query(
      &database(files).ok()?,
      "SELECT k FROM channels WHERE k LIKE ? LIMIT 1",
      &[format!("%:{channel:0>20}")],
   )
   .ok()?;
   let guild = rows.first("k")?.text()?.split_once(':')?.0.parse().ok()?;
   (guild != 0).then_some(guild)
}

#[must_use]
pub fn channel_type(files: &Path, channel: u64) -> Option<u16> {
   #[derive(serde::Deserialize)]
   struct Channel {
      #[serde(rename = "type")]
      kind: u16,
   }
   let rows = query(
      &database(files).ok()?,
      "SELECT v FROM channels WHERE k LIKE ? LIMIT 1",
      &[format!("%:{channel:0>20}")],
   )
   .ok()?;
   serde_json::from_str::<Channel>(rows.first("v")?.text()?)
      .ok()
      .map(|channel| channel.kind)
}

#[must_use]
pub fn message(files: &Path, id: u64) -> Option<serde_json::Value> {
   let rows = query(
      &database(files).ok()?,
      "SELECT v FROM messages WHERE k LIKE ? LIMIT 1",
      &[format!("%:{id:020}")],
   )
   .ok()?;
   serde_json::from_str(rows.first("v")?.text()?).ok()
}

pub fn query(database: &Path, sql: &str, args: &[String]) -> Result<Rows, StoreError> {
   crate::platform()
      .ok_or(StoreError::NotStarted)?
      .query(database, sql, args)
}

#[cfg(feature = "sqlite")]
fn open(database: &Path) -> rusqlite::Result<Connection> {
   let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
   if cfg!(windows) {
      return Connection::open_with_flags(database, flags);
   }
   let path = database
      .to_string_lossy()
      .replace('%', "%25")
      .replace('?', "%3f")
      .replace('#', "%23");
   let conn = Connection::open_with_flags(
      format!("file:{path}?vfs=unix-none"),
      flags | OpenFlags::SQLITE_OPEN_URI,
   )?;

   conn.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)?;
   conn.query_row("PRAGMA locking_mode = EXCLUSIVE", [], |_| Ok(()))?;
   Ok(conn)
}

#[cfg(feature = "sqlite")]
pub fn sqlite(database: &Path, sql: &str, args: &[String]) -> Result<Rows, StoreError> {
   let conn = open(database)?;
   let _ = conn.busy_timeout(Duration::from_secs(3));
   let mut stmt = conn.prepare(sql)?;
   let columns = stmt.column_names().map(str::to_owned).collect::<Vec<_>>();
   let col_count = columns.len();

   let mut cursor = stmt.query(params_from_iter(args.iter().map(String::as_str)))?;
   let mut rows = Vec::new();
   while rows.len() < ROW_LIMIT
      && let Some(row) = cursor.next()?
   {
      let mut cells = Vec::with_capacity(col_count);
      for index in 0..col_count {
         let cell = match row.get_ref(index)? {
            ValueRef::Null => Cell::Null,
            ValueRef::Integer(value) => Cell::Integer(value),
            ValueRef::Real(value) => Cell::Float(value),
            ValueRef::Text(bytes) => Cell::Text(String::from_utf8_lossy(bytes).into_owned()),
            ValueRef::Blob(bytes) => Cell::Blob(bytes.to_vec()),
         };
         cells.push(cell);
      }
      rows.push(cells);
   }
   Ok(Rows { columns, rows })
}

#[cfg(feature = "sqlite")]
impl From<rusqlite::Error> for StoreError {
   fn from(err: rusqlite::Error) -> Self {
      Self::Sql {
         message: err.to_string(),
      }
   }
}

#[cfg(test)]
mod tests {
   use std::time::{
      Duration,
      SystemTime,
   };

   use super::*;

   #[test]
   fn reads_the_microphone_and_push_to_talk() {
      let files = std::env::temp_dir().join(format!("phoenix-microphone-{}", std::process::id()));
      fs::create_dir_all(&files).unwrap();
      let read = |voice: &str| {
         let prefs = serde_json::json!({ "libdiscord.voice.preferences": voice });
         fs::write(files.join("device_prefs.json"), prefs.to_string()).unwrap();
         microphone(&files)
      };
      let found = read(r#"{"input_device":"{0.0.1}.{a}","input_mode":{"push_to_talk":true}}"#).unwrap();
      assert_eq!(found.device.as_deref(), Some("{0.0.1}.{a}"));
      assert!(found.push_to_talk);
      let found = read(r#"{"input_device":"default"}"#).unwrap();
      assert_eq!(found, Microphone::default());
      assert_eq!(read("broken"), None);
      fs::remove_dir_all(&files).unwrap();
      assert_eq!(microphone(&files), None);
   }

   #[test]
   fn database_prefers_the_main_account() {
      let files = std::env::temp_dir().join(format!("phoenix-store-{}", std::process::id()));
      let _ = fs::remove_dir_all(&files);
      let cache = |id: &str, age: u64| {
         let dir = files.join("store").join(id);
         fs::create_dir_all(&dir).unwrap();
         let file = fs::File::create(dir.join("cache.sqlite")).unwrap();
         file
            .set_modified(SystemTime::now() - Duration::from_secs(age))
            .unwrap();
         dir.join("cache.sqlite")
      };
      let front = cache("1", 60);
      let newest = cache("2", 0);
      assert_eq!(database(&files).unwrap(), newest);
      let prefs = |main: &str| {
         fs::write(
            files.join("device_prefs.json"),
            format!(r#"{{"desktop.main_account":"{main}","other":1}}"#),
         )
         .unwrap();
      };
      prefs("1");
      assert_eq!(database(&files).unwrap(), front);
      for unusable in ["3", "../2", ""] {
         prefs(unusable);
         assert_eq!(database(&files).unwrap(), newest);
      }
      fs::remove_dir_all(&files).unwrap();
   }

   #[test]
   fn the_account_on_screen_beats_the_main_account() {
      let files = std::env::temp_dir().join(format!("phoenix-store-front-{}", std::process::id()));
      let _ = fs::remove_dir_all(&files);
      for id in ["1", "2"] {
         let dir = files.join("store").join(id);
         fs::create_dir_all(&dir).unwrap();
         fs::File::create(dir.join("cache.sqlite")).unwrap();
      }
      fs::write(
         files.join("device_prefs.json"),
         r#"{"desktop.main_account":"2"}"#,
      )
      .unwrap();
      let of = |id: &str| files.join("store").join(id).join("cache.sqlite");
      assert_eq!(database_of(&files, Some(1)).unwrap(), of("1"));
      assert_eq!(database_of(&files, None).unwrap(), of("2"));
      assert_eq!(database_of(&files, Some(3)).unwrap(), of("2"));
      fs::remove_dir_all(&files).unwrap();
   }
}
