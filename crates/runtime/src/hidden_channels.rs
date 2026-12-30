use std::{
   collections::BTreeMap,
   path::Path,
   time::Duration,
};

use serde_json::Value;

const PLUGIN: &str = "show-hidden-channels";
const EVENT: &str = "CHANNEL_UPDATE";
const ORIGINAL: &str = "original:";
const LOCK: &str = "🔒 ";
const TOPIC: &str = "Locked. Discord hides the name and messages of this channel from you.";
const SEE_CHANNEL: u64 = 1 << 10;
const MEMBER: u64 = 1;
const WAIT: Duration = Duration::from_secs(10);
const ROUNDS: usize = 12;

type Originals = BTreeMap<u64, BTreeMap<u64, Value>>;

pub fn check() {
   let started = std::thread::Builder::new()
      .name("velacord-hidden-channels".to_owned())
      .spawn(run);
   if let Err(err) = started {
      log::warn!("hidden channels: {err}");
   }
}

fn run() {
   let Some(state) = crate::state() else {
      return;
   };
   let mut kept = None;
   for _ in 0..ROUNDS {
      std::thread::sleep(WAIT);
      if wanted() {
         return;
      }
      let originals = kept.get_or_insert_with(|| originals(&state.file_in_storage(PLUGIN)));
      if originals.is_empty() {
         return;
      }
      let Some(event) = crate::gateway::event(EVENT) else {
         return;
      };
      let mut open = 0;
      for (&user, originals) in originals.iter() {
         let database = state
            .folder_for_files()
            .join("store")
            .join(user.to_string())
            .join("cache.sqlite");
         if !database.is_file() {
            continue;
         }
         let left = match left_open(&database, user, originals) {
            Ok(left) => left,
            Err(err) => {
               log::warn!("hidden channels: {err}");
               continue;
            },
         };
         if crate::account::person_signed_in() == Some(user) {
            open += left.len();
         }
         if !left.is_empty() {
            log::info!(
               "hidden channels: hiding {} channels the plugin left open",
               left.len()
            );
         }
         for original in left {
            crate::gateway::line_up_for(event, original.to_string(), Some(user));
         }
      }
      if open == 0 && crate::account::person_signed_in().is_some() {
         return;
      }
   }
}

fn wanted() -> bool {
   crate::plugins()
      .iter()
      .any(|plugin| plugin.name == PLUGIN && plugin.state.is_on())
}

fn originals(storage: &Path) -> Originals {
   let mut found = Originals::new();
   let Some(values) = std::fs::read(storage)
      .ok()
      .and_then(|bytes| serde_json::from_slice::<BTreeMap<String, Value>>(&bytes).ok())
   else {
      return found;
   };
   for (key, value) in values {
      let ids = key
         .strip_prefix(ORIGINAL)
         .and_then(|ids| ids.split_once(':'))
         .and_then(|(user, channel)| Some((user.parse().ok()?, channel.parse().ok()?)));
      if let Some((user, channel)) = ids
         && value.is_object()
      {
         found.entry(user).or_default().insert(channel, value);
      }
   }
   found
}

fn left_open<'a>(
   database: &Path,
   user: u64,
   originals: &'a BTreeMap<u64, Value>,
) -> Result<Vec<&'a Value>, crate::store::StoreTrouble> {
   let rows = crate::store::query(database, "SELECT CAST(v AS TEXT) AS v FROM channels", &[])?;
   Ok(rows
      .rows
      .iter()
      .filter_map(|row| serde_json::from_str::<Value>(row.first()?.text()?).ok())
      .filter(|channel| is_open(channel, user))
      .filter_map(|channel| originals.get(&number(channel.get("id"))?))
      .collect())
}

fn number(value: Option<&Value>) -> Option<u64> {
   match value? {
      Value::String(text) => text.parse().ok(),
      other => other.as_u64(),
   }
}

fn is_open(channel: &Value, user: u64) -> bool {
   let text = |field: &str| {
      channel
         .get(field)
         .and_then(Value::as_str)
         .unwrap_or_default()
   };
   let opened = |overwrite: &Value| {
      number(overwrite.get("id")) == Some(user)
         && number(overwrite.get("type")) == Some(MEMBER)
         && number(overwrite.get("allow")).unwrap_or(0) & SEE_CHANNEL != 0
   };
   text("name").starts_with(LOCK)
      || text("topic") == TOPIC
      || channel
         .get("permission_overwrites")
         .and_then(Value::as_array)
         .is_some_and(|list| list.iter().any(opened))
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn finds_channels_the_plugin_left_open() {
      let open = serde_json::json!({
         "id": "5",
         "name": "staff",
         "permission_overwrites": [{"id": "7", "type": 1, "allow": "1024", "deny": "0"}],
      });
      assert!(is_open(&open, 7));
      assert!(!is_open(&open, 8));
      assert!(is_open(
         &serde_json::json!({"id": 5, "name": "🔒 staff"}),
         8
      ));
      assert!(!is_open(
         &serde_json::json!({"id": 5, "name": "staff", "topic": null}),
         7
      ));
   }

   #[test]
   fn reads_the_originals_of_every_account() {
      let file = std::env::temp_dir().join(format!("velacord-hidden-{}.json", std::process::id()));
      std::fs::write(
         &file,
         r#"{"original:1:5":{"id":"5"},"original:2:6":{"id":"6"},"original:7":{"id":"7"},"fine:1:8":"1"}"#,
      )
      .unwrap();
      let found = originals(&file);
      std::fs::remove_file(&file).unwrap();
      assert_eq!(found.keys().copied().collect::<Vec<_>>(), [1, 2]);
      assert_eq!(found[&1].keys().copied().collect::<Vec<_>>(), [5]);
      assert!(originals(&file).is_empty());
   }
}
