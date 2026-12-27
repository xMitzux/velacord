use std::collections::BTreeSet;

use crate::{
   lists::{
      COMPARED,
      Entries,
      Kind,
      Lists,
      Saved,
   },
   velacord::plugin::{
      discord::get,
      json::Value,
      log::{
         Level,
         write,
      },
   },
};

const LONGEST_BREAK_MS: u64 = 3 * 24 * 60 * 60 * 1000;
const LONG_LIST: usize = 6;
const FRIEND: i64 = 1;
const GROUP: i64 = 3;

async fn ask(path: &str) -> Option<Value> {
   match get(path.to_owned()).await {
      Ok(answer) if answer.status == 200 => Value::parse(&answer.body),
      Ok(answer) => {
         write(
            Level::Info,
            &format!("Discord didn't confirm the lists, status {}", answer.status),
         );
         None
      },
      Err(err) => {
         write(
            Level::Info,
            &format!("Discord didn't confirm the lists: {}", err.name()),
         );
         None
      },
   }
}

fn ids(list: &Value, only: Option<i64>) -> BTreeSet<u64> {
   list
      .items()
      .iter()
      .filter(|item| {
         only.is_none() || item.get("type").and_then(|kind| kind.integer()) == only
      })
      .filter_map(|item| item.get("id")?.unsigned())
      .collect()
}

async fn still_there(kind: Kind, me: u64) -> Option<BTreeSet<u64>> {
   if ask("/users/@me").await?.get("id")?.unsigned() != Some(me) {
      return None;
   }
   let (path, only) = match kind {
      Kind::Friend | Kind::Request => ("/users/@me/relationships", Some(FRIEND)),
      Kind::Server => ("/users/@me/guilds?limit=200", None),
      Kind::Group => ("/users/@me/channels", Some(GROUP)),
   };
   Some(ids(&ask(path).await?, only))
}

const fn looks_incomplete(before: usize, now: usize, missing: usize) -> bool {
   before > 0 && (now == 0 || (before >= LONG_LIST && missing * 2 > before))
}

pub async fn missing_since(
   saved: &Saved,
   lists: &mut Lists,
   me: u64,
   now: u64,
) -> Vec<(Kind, u64, String)> {
   let mut lost = Vec::new();
   if now.saturating_sub(saved.at) > LONGEST_BREAK_MS {
      return lost;
   }
   for kind in COMPARED {
      let before = saved.of(kind);
      let current = lists.of(kind);
      let missing = before
         .iter()
         .filter(|(id, _)| !current.contains_key(id))
         .map(|(id, entry)| (*id, entry.clone()))
         .collect::<Entries>();
      if missing.is_empty() {
         continue;
      }
      let confirmed = if looks_incomplete(before.len(), current.len(), missing.len()) {
         write(
            Level::Info,
            &format!("the {} list looks incomplete, nothing is reported", kind.word()),
         );
         None
      } else {
         still_there(kind, me).await
      };
      for (id, entry) in missing {
         if confirmed.as_ref().is_some_and(|there| !there.contains(&id)) {
            lost.push((kind, id, entry.name));
         } else {
            lists.of_mut(kind).insert(id, entry);
         }
      }
   }
   lost
}

#[cfg(test)]
mod tests {
   use super::looks_incomplete;

   #[test]
   fn a_list_that_lost_too_much_is_not_trusted() {
      assert!(looks_incomplete(1, 0, 1));
      assert!(looks_incomplete(6, 2, 4));
      assert!(!looks_incomplete(6, 3, 3));
      assert!(!looks_incomplete(5, 1, 4));
      assert!(!looks_incomplete(0, 0, 0));
   }
}
