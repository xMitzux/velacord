use std::{
   cell::RefCell,
   collections::{
      HashMap,
      HashSet,
   },
};

use velacord::plugin::{
   host::{
      current_user,
      defer,
      now,
   },
   json::Value,
   log::{
      Level,
      write,
   },
   stores::{
      Cell,
      Rows,
      sql,
   },
   ui::{
      Decorator,
      Piece,
      Rendered,
      add_profile_section,
   },
};

const FRESH_MS: u64 = 60_000;
const SHOWN_NAMES: usize = 4;
const REMEMBERED: usize = 500;

thread_local! {
   static SECTION: RefCell<Option<Decorator>> = const { RefCell::new(None) };
   static FOUND: RefCell<HashMap<u64, (Vec<String>, u64)>> = RefCell::new(HashMap::new());
   static LOOKING: RefCell<HashSet<u64>> = RefCell::new(HashSet::new());
}

fn cell_text(rows: &Rows, row: &[Cell], column: &str) -> Option<String> {
   let index = rows.columns.iter().position(|name| name == column)?;
   match row.get(index)? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Integer(number) => Some(number.to_string()),
      Cell::Real(number) => Some(number.to_string()),
      Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Null => None,
   }
}

fn padded(id: u64) -> String {
   format!("{id:020}")
}

async fn user_names(ids: &[u64]) -> HashMap<u64, String> {
   if ids.is_empty() {
      return HashMap::new();
   }
   let marks = vec!["?"; ids.len()].join(",");
   let query = format!(
      "SELECT k, json_extract(CAST(v AS TEXT), '$.global_name') AS shown, \
       json_extract(CAST(v AS TEXT), '$.username') AS username FROM users WHERE k IN ({marks})"
   );
   let Ok(rows) = sql(query, ids.iter().map(|id| padded(*id)).collect()).await else {
      return HashMap::new();
   };
   rows
      .rows
      .iter()
      .filter_map(|row| {
         let id = cell_text(&rows, row, "k")?.trim_start_matches('0').parse().ok()?;
         let name = cell_text(&rows, row, "shown")
            .filter(|name| !name.is_empty())
            .or_else(|| cell_text(&rows, row, "username"))?;
         Some((id, name))
      })
      .collect()
}

async fn mutual_groups(user: u64) -> Result<Vec<String>, String> {
   let rows = sql(
      "SELECT json_extract(CAST(v AS TEXT), '$.name') AS name, \
       json_extract(CAST(v AS TEXT), '$.recipient_ids') AS people FROM channels \
       WHERE json_extract(CAST(v AS TEXT), '$.type') = 3"
         .to_owned(),
      Vec::new(),
   )
   .await?;
   let me = current_user();
   let mut groups = Vec::new();
   for row in &rows.rows {
      let people = cell_text(&rows, row, "people")
         .and_then(|text| Value::parse(&text))
         .map(|list| list.items().iter().filter_map(Value::unsigned).collect::<Vec<_>>())
         .unwrap_or_default();
      if !people.contains(&user) {
         continue;
      }
      let name = cell_text(&rows, row, "name").filter(|name| !name.trim().is_empty());
      groups.push((name, people));
   }
   let unnamed = groups
      .iter()
      .filter(|(name, _)| name.is_none())
      .flat_map(|(_, people)| people.iter().copied())
      .filter(|id| Some(*id) != me)
      .collect::<HashSet<_>>()
      .into_iter()
      .collect::<Vec<_>>();
   let names = user_names(&unnamed).await;
   let mut shown = groups
      .into_iter()
      .map(|(name, people)| {
         name.unwrap_or_else(|| {
            let members = people
               .iter()
               .filter(|id| Some(**id) != me)
               .map(|id| names.get(id).cloned().unwrap_or_else(|| "someone".to_owned()))
               .collect::<Vec<_>>();
            if members.is_empty() {
               "Unnamed group".to_owned()
            } else {
               members.join(", ")
            }
         })
      })
      .collect::<Vec<_>>();
   shown.sort_by_key(|name| name.to_lowercase());
   Ok(shown)
}

fn summary(groups: &[String]) -> String {
   let listed = groups
      .iter()
      .take(SHOWN_NAMES)
      .cloned()
      .collect::<Vec<_>>()
      .join(" · ");
   let more = groups.len().saturating_sub(SHOWN_NAMES);
   let count = if groups.len() == 1 {
      "1 group".to_owned()
   } else {
      format!("{} groups", groups.len())
   };
   if more > 0 {
      format!("{count}: {listed} and {more} more")
   } else {
      format!("{count}: {listed}")
   }
}

struct MutualGroupDms;

#[velacord_sdk::plugin(
   grants: [gateway],
   description: "Shows the group chats you share with someone on their profile",
   version: "1.0.0",
   author: "Velacord",
)]
impl Plugin for MutualGroupDms {
   async fn init() -> Result<(), String> {
      let section =
         add_profile_section(0, "Mutual group chats", 0).map_err(|err| err.name().to_owned())?;
      SECTION.set(Some(section));
      Ok(())
   }

   fn render(_tag: u32, id: u64) -> Option<Rendered> {
      if current_user() == Some(id) {
         return None;
      }
      let known = FOUND.with_borrow(|found| found.get(&id).cloned());
      let stale = known
         .as_ref()
         .is_none_or(|(_, at)| now().saturating_sub(*at) > FRESH_MS);
      if stale && LOOKING.with_borrow_mut(|looking| looking.insert(id)) {
         defer(0, id);
      }
      let (groups, _) = known?;
      if groups.is_empty() {
         return None;
      }
      Some(Rendered {
         pieces: vec![Piece {
            text:  summary(&groups),
            color: None,
            icons: Vec::new(),
         }],
         tint:   None,
      })
   }

   async fn deferred(_tag: u32, id: u64) {
      let groups = match mutual_groups(id).await {
         Ok(groups) => groups,
         Err(err) => {
            write(Level::Warn, &format!("mutual-group-dms: {err}"));
            Vec::new()
         },
      };
      FOUND.with_borrow_mut(|found| {
         if found.len() >= REMEMBERED {
            found.clear();
         }
         found.insert(id, (groups, now()));
      });
      LOOKING.with_borrow_mut(|looking| looking.remove(&id));
      SECTION.with_borrow(|section| {
         if let Some(section) = section {
            section.invalidate(Some(id));
         }
      });
   }
}
