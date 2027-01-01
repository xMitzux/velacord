use std::{
   collections::HashMap,
   fs,
   path::{
      Path,
      PathBuf,
   },
   sync::Mutex,
};

use serde::{
   Deserialize,
   Serialize,
   Serializer,
   de::DeserializeOwned,
};
use serde_json::value::RawValue;

use crate::{
   account::AccountInFront,
   shared::held,
};

pub const ROWS_PER_ANSWER: usize = 10_000;

const CACHE: &str = "cache.sqlite";

#[derive(Debug, flub::Error)]
pub enum StoreTrouble {
   #[error(transparent)]
   Backend(Box<dyn std::error::Error + Send + Sync>),
   #[error("{dir} has no store of Discord")]
   Missing { dir: PathBuf },
   #[error("Discord isn't up yet")]
   NotStarted,
   #[error("{message}")]
   Sql { message: String },
}

#[derive(Serialize)]
#[serde(untagged)]
pub enum Cell {
   Blob(Vec<u8>),
   Float(f64),
   Integer(i64),
   Null,
   Text(String),
}

impl Cell {
   #[must_use]
   pub fn text(&self) -> Option<&str> {
      match self {
         Self::Blob(bytes) => str::from_utf8(bytes).ok(),
         Self::Text(text) => Some(text),
         _ => None,
      }
   }
}

pub struct Rows {
   pub rows:    Vec<Vec<Cell>>,
   pub columns: Vec<String>,
}

impl Rows {
   #[must_use]
   pub fn first(&self, column: &str) -> Option<&Cell> {
      let mut cells = self.columns.iter().zip(self.rows.first()?);
      cells.find_map(|(name, cell)| (name == column).then_some(cell))
   }
}

struct Row<'a> {
   columns: &'a [String],
   cells:   &'a [Cell],
}

impl Serialize for Row<'_> {
   fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
      serializer.collect_map(self.columns.iter().zip(self.cells))
   }
}

impl Serialize for Rows {
   fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
      let columns = &self.columns;
      serializer.collect_seq(self.rows.iter().map(|cells| Row { columns, cells }))
   }
}

fn folders(files: &Path) -> impl Iterator<Item = fs::DirEntry> {
   let store = fs::read_dir(files.join("store"));
   store.into_iter().flatten().flatten()
}

#[must_use]
pub fn accounts(files: &Path) -> Vec<u64> {
   let ids = folders(files).filter_map(|folder| folder.file_name().to_str()?.parse().ok());
   ids.collect()
}

fn preference<T: DeserializeOwned>(files: &Path, name: &str) -> Option<T> {
   let saved = fs::read(files.join("device_prefs.json")).ok()?;
   let saved = serde_json::from_slice::<HashMap<String, &RawValue>>(&saved).ok()?;
   serde_json::from_str(saved.get(name)?.get()).ok()
}

#[must_use]
pub fn main_account(files: &Path) -> Option<String> {
   let id = preference::<String>(files, "desktop.main_account")?;
   let is_number = !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit());
   is_number.then_some(id)
}

pub fn database(files: &Path) -> Result<PathBuf, StoreTrouble> {
   let front = crate::platform().map(|platform| platform.account_in_front());
   let front = match front {
      Some(AccountInFront::User(user)) => Some(user.to_string()),
      _ => None,
   };
   database_of(files, front)
}

fn database_of(files: &Path, front: Option<String>) -> Result<PathBuf, StoreTrouble> {
   let dir = files.join("store");
   let cache = |account: String| Some(dir.join(account).join(CACHE)).filter(|file| file.is_file());
   let known = front
      .and_then(cache)
      .or_else(|| main_account(files).and_then(cache));
   let latest = || {
      let caches = folders(files).map(|folder| folder.path().join(CACHE));
      let dated = caches.filter_map(|file| Some((file.metadata().ok()?.modified().ok()?, file)));
      dated.max().map(|(_, file)| file)
   };
   match known.or_else(latest) {
      Some(file) => Ok(file),
      None => Err(StoreTrouble::Missing { dir }),
   }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Microphone {
   pub device:       Option<String>,
   pub push_to_talk: bool,
}

#[derive(Deserialize)]
struct VoicePreferences {
   input_device: Option<String>,
   input_mode:   Option<InputMode>,
}

#[derive(Deserialize)]
struct InputMode {
   push_to_talk: Option<bool>,
}

#[must_use]
pub fn microphone(files: &Path) -> Option<Microphone> {
   let voice = preference::<String>(files, "libdiscord.voice.preferences")?;
   let VoicePreferences {
      input_device,
      input_mode,
   } = serde_json::from_str(&voice).ok()?;
   Some(Microphone {
      push_to_talk: input_mode.and_then(|mode| mode.push_to_talk) == Some(true),
      device:       input_device.filter(|device| device.starts_with('{')),
   })
}

pub fn query(database: &Path, sql: &str, args: &[String]) -> Result<Rows, StoreTrouble> {
   let platform = crate::platform().ok_or(StoreTrouble::NotStarted)?;
   platform.query(database, sql, args)
}

pub fn meta(database: &Path, key: &str) -> Result<Option<String>, StoreTrouble> {
   one_text(database, "SELECT v FROM meta WHERE k = ?", key.to_owned())
}

fn one_text(database: &Path, sql: &str, arg: String) -> Result<Option<String>, StoreTrouble> {
   let rows = query(database, sql, &[arg])?.rows;
   let cell = rows.first().and_then(|cells| cells.first()?.text());
   Ok(cell.map(str::to_owned))
}

#[must_use]
pub fn person_signed_in(files: &Path) -> Option<u64> {
   #[derive(Deserialize)]
   struct Me {
      id: serde_json::Value,
   }

   static LAST: Mutex<Option<(PathBuf, u64)>> = Mutex::new(None);

   let database = database(files).ok()?;
   if let Some((of, user)) = &*held(&LAST)
      && *of == database
   {
      return Some(*user);
   }
   let me = meta(&database, "me").ok()??;
   let Me { id } = serde_json::from_str(&me).ok()?;
   let user = match id.as_str() {
      Some(id) => id.parse().ok()?,
      None => id.as_u64()?,
   };
   *held(&LAST) = Some((database, user));
   Some(user)
}

pub fn own_settings(files: &Path, account: u64) -> Result<Option<Vec<u8>>, StoreTrouble> {
   const FIND: &str = "SELECT v FROM user_settings_proto WHERE k = ?";

   let database = files.join("store").join(account.to_string()).join(CACHE);
   if !database.is_file() {
      return Ok(None);
   }
   let found = query(&database, FIND, &["settings.preloaded".to_owned()])?;
   let cell = found.rows.into_iter().flatten().next();
   Ok(match cell {
      Some(Cell::Blob(settings)) => Some(settings),
      _ => None,
   })
}

fn ending_with(files: &Path, id: u64, sql: &str) -> Option<String> {
   one_text(&database(files).ok()?, sql, format!("%:{id:020}")).ok()?
}

#[must_use]
pub fn server_of_channel(files: &Path, channel: u64) -> Option<u64> {
   let key = ending_with(
      files,
      channel,
      "SELECT k FROM channels WHERE k LIKE ? LIMIT 1",
   )?;
   let (guild, _) = key.split_once(':')?;
   guild.parse().ok().filter(|&guild| guild != 0)
}

#[must_use]
pub fn type_of_channel(files: &Path, channel: u64) -> Option<u16> {
   #[derive(Deserialize)]
   struct Channel {
      r#type: u16,
   }

   let saved = ending_with(
      files,
      channel,
      "SELECT v FROM channels WHERE k LIKE ? LIMIT 1",
   )?;
   let Channel { r#type } = serde_json::from_str(&saved).ok()?;
   Some(r#type)
}

#[must_use]
pub fn message(files: &Path, id: u64) -> Option<serde_json::Value> {
   let saved = ending_with(files, id, "SELECT v FROM messages WHERE k LIKE ? LIMIT 1")?;
   serde_json::from_str(&saved).ok()
}

#[cfg(feature = "sqlite")] pub use on_disk::sqlite;

#[cfg(feature = "sqlite")]
mod on_disk {
   use std::{
      path::Path,
      time::Duration,
   };

   use rusqlite::{
      Connection,
      OpenFlags,
      config::DbConfig,
      params_from_iter,
      types::ValueRef,
   };

   use super::{
      Cell,
      ROWS_PER_ANSWER,
      Rows,
      StoreTrouble,
   };

   const PATIENCE: Duration = Duration::from_secs(3);

   impl From<rusqlite::Error> for StoreTrouble {
      fn from(error: rusqlite::Error) -> Self {
         let message = error.to_string();
         Self::Sql { message }
      }
   }

   impl From<ValueRef<'_>> for Cell {
      fn from(value: ValueRef<'_>) -> Self {
         match value {
            ValueRef::Blob(bytes) => Self::Blob(bytes.to_vec()),
            ValueRef::Integer(whole) => Self::Integer(whole),
            ValueRef::Null => Self::Null,
            ValueRef::Real(number) => Self::Float(number),
            ValueRef::Text(text) => Self::Text(String::from_utf8_lossy(text).into_owned()),
         }
      }
   }

   fn read_only(file: &Path) -> rusqlite::Result<Connection> {
      let mode = OpenFlags::SQLITE_OPEN_NO_MUTEX | OpenFlags::SQLITE_OPEN_READ_ONLY;
      if cfg!(windows) {
         return Connection::open_with_flags(file, mode);
      }
      let mut address = "file:".to_owned();
      for ch in file.to_string_lossy().chars() {
         match ch {
            '%' => address += "%25",
            '?' => address += "%3f",
            '#' => address += "%23",
            _ => address.push(ch),
         }
      }
      address += "?vfs=unix-none";
      let database = Connection::open_with_flags(address, mode | OpenFlags::SQLITE_OPEN_URI)?;
      database.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)?;
      database.query_row("PRAGMA locking_mode = EXCLUSIVE", [], |_| Ok(()))?;
      Ok(database)
   }

   pub fn sqlite(file: &Path, sql: &str, args: &[String]) -> Result<Rows, StoreTrouble> {
      let database = read_only(file)?;
      database.busy_timeout(PATIENCE)?;
      let mut question = database.prepare(sql)?;
      let columns = question.column_names().into_iter().map(str::to_owned);
      let columns = columns.collect::<Vec<_>>();
      let cells = |row: &rusqlite::Row<'_>| {
         let cells = (0..columns.len()).map(|at| row.get_ref(at).map(Cell::from));
         cells.collect::<rusqlite::Result<Vec<_>>>()
      };
      let found = question.query_map(params_from_iter(args), cells)?;
      let rows = found
         .take(ROWS_PER_ANSWER)
         .collect::<rusqlite::Result<_>>()?;
      Ok(Rows { columns, rows })
   }
}

#[cfg(test)]
mod tests {
   use std::time::{
      Duration,
      SystemTime,
   };

   use super::*;

   struct Files(PathBuf);

   impl Files {
      fn new(name: &str) -> Self {
         let files = std::env::temp_dir().join(format!("velacord-{name}-{}", std::process::id()));
         fs::create_dir_all(files.join("store")).unwrap();
         Self(files)
      }

      fn cache(&self, account: &str, age: u64) -> PathBuf {
         let folder = self.0.join("store").join(account);
         fs::create_dir_all(&folder).unwrap();
         let cache = fs::File::create(folder.join(CACHE)).unwrap();
         cache
            .set_modified(SystemTime::now() - Duration::from_secs(age))
            .unwrap();
         folder.join(CACHE)
      }

      fn prefer(&self, name: &str, value: &str) {
         let saved = serde_json::json!({ "other": [1.5, null], name: value });
         fs::write(self.0.join("device_prefs.json"), saved.to_string()).unwrap();
      }
   }

   impl Drop for Files {
      fn drop(&mut self) {
         fs::remove_dir_all(&self.0).unwrap();
      }
   }

   #[test]
   fn the_right_account_has_the_database() {
      let files = Files::new("accounts");
      let of = |front: Option<&str>| database_of(&files.0, front.map(str::to_owned));
      assert!(matches!(of(Some("1")), Err(StoreTrouble::Missing { .. })));
      let (old, new) = (files.cache("1", 60), files.cache("2", 0));
      assert_eq!(of(None).unwrap(), new);
      assert_eq!(of(Some("1")).unwrap(), old);
      files.prefer("desktop.main_account", "1");
      assert_eq!(of(None).unwrap(), old);
      assert_eq!(of(Some("3")).unwrap(), old);
      assert_eq!(of(Some("2")).unwrap(), new);
      for unusable in ["3", "../1", ""] {
         files.prefer("desktop.main_account", unusable);
         assert_eq!(of(None).unwrap(), new);
      }
      fs::create_dir(files.0.join("store/x")).unwrap();
      let mut found = accounts(&files.0);
      found.sort_unstable();
      assert_eq!(found, [1, 2]);
   }

   #[test]
   fn the_microphone_comes_from_the_voice_preferences() {
      let files = Files::new("microphone");
      let read = |voice: &str| {
         files.prefer("libdiscord.voice.preferences", voice);
         microphone(&files.0)
      };
      assert_eq!(microphone(&files.0), None);
      let voice = r#"{"input_device":"{0.0.1}.{a}","input_mode":{"push_to_talk":true}}"#;
      let expected = Microphone {
         device:       Some("{0.0.1}.{a}".to_owned()),
         push_to_talk: true,
      };
      assert_eq!(read(voice), Some(expected));
      assert_eq!(
         read(r#"{"input_device":"default","x":1}"#),
         Some(Microphone::default())
      );
      assert_eq!(read("broken"), None);
   }

   #[test]
   fn rows_become_objects() {
      let rows = Rows {
         columns: vec!["k".to_owned(), "v".to_owned()],
         rows:    vec![
            vec![Cell::Text("a".to_owned()), Cell::Integer(-1)],
            vec![Cell::Blob(vec![98]), Cell::Null],
            vec![Cell::Float(0.5)],
         ],
      };
      let json = serde_json::to_string(&rows).unwrap();
      assert_eq!(json, r#"[{"k":"a","v":-1},{"k":[98],"v":null},{"k":0.5}]"#);
      assert_eq!(rows.first("k").and_then(Cell::text), Some("a"));
      assert!(rows.first("v").is_some_and(|cell| cell.text().is_none()));
      assert!(rows.first("x").is_none());
      assert_eq!(rows.rows[1][0].text(), Some("b"));
   }
}
