use std::collections::{
   HashMap,
   HashSet,
};

use velacord_sdk::{
   Tree,
   app,
   marks,
   marks::{
      Drawing,
      Marker,
   },
   names,
   past,
};

const FRESH_FOR: u64 = 60_000;
const SHOWN_NAMES: usize = 4;
const REMEMBERED: usize = 500;

velacord_sdk::memory! {
   SECTION: Option<Marker>;
   FOUND: HashMap<u64, (Vec<String>, u64)>;
   LOOKING: HashSet<u64>;
}

async fn user_names(ids: &[u64]) -> HashMap<u64, String> {
   let people = names::people(ids).await;
   let named = people.iter().map(|person| person.id.zip(person.name()));
   named.flatten().collect()
}

async fn mutual_groups(user: u64) -> Result<Vec<String>, String> {
   let rows = past::ask(
      "SELECT json_extract(CAST(v AS TEXT), '$.name') AS name, \
       json_extract(CAST(v AS TEXT), '$.recipient_ids') AS people FROM channels \
       WHERE json_extract(CAST(v AS TEXT), '$.type') = 3"
         .to_owned(),
      Vec::new(),
   )
   .await?;
   let me = app::me();
   let mut groups = Vec::new();
   for row in &rows.rows {
      let people = row.list(1);
      let people = people.iter().filter_map(Tree::as_id).collect::<Vec<_>>();
      if !people.contains(&user) {
         continue;
      }
      let name = row.text(0);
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
               .map(|id| {
                  names
                     .get(id)
                     .cloned()
                     .unwrap_or_else(|| "someone".to_owned())
               })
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
   description: "Shows the group chats you share with someone on their profile",
   version: "1.0.0",
   author: "Velacord",
)]
impl Plugin for MutualGroupDms {
   async fn start() -> Result<(), String> {
      let section =
         marks::add_section(0u32, "Mutual group chats", 0).map_err(|err| err.name().to_owned())?;
      SECTION.set(Some(section));
      Ok(())
   }

   fn draw(_tag: u32, id: u64) -> Option<Drawing> {
      if app::me() == Some(id) {
         return None;
      }
      let known = FOUND.with_borrow(|found| found.get(&id).cloned());
      let stale = known
         .as_ref()
         .is_none_or(|(_, at)| app::clock().saturating_sub(*at) > FRESH_FOR);
      if stale && LOOKING.with_borrow_mut(|looking| looking.insert(id)) {
         app::later(0u32, id);
      }
      let (groups, _) = known?;
      if groups.is_empty() {
         return None;
      }
      Some(Drawing::words(summary(&groups), None))
   }

   async fn later(_tag: u32, id: u64) {
      let groups = match mutual_groups(id).await {
         Ok(groups) => groups,
         Err(err) => {
            app::warn(&format!("mutual-group-dms: {err}"));
            Vec::new()
         },
      };
      FOUND.with_borrow_mut(|found| {
         if found.len() >= REMEMBERED {
            found.clear();
         }
         found.insert(id, (groups, app::clock()));
      });
      LOOKING.with_borrow_mut(|looking| looking.remove(&id));
      SECTION.with_borrow(|section| {
         if let Some(section) = section {
            section.refresh(Some(id));
         }
      });
   }
}
