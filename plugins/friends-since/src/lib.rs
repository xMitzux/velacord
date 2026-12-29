mod cache;
mod clock;

use std::{
   cell::RefCell,
   collections::{
      HashMap,
      HashSet,
   },
};

use velacord_sdk::{
   app,
   events::{
      self,
      Event,
      Heard,
      Listener,
      Only,
   },
   marks::{
      self,
      Drawing,
      Marker,
      Piece,
   },
};

use crate::{
   cache::{
      cell_text,
      first_row,
   },
   clock::{
      date,
      iso_ms,
      span,
   },
};

const FRIEND: i64 = 1;
const REMEMBERED: usize = 2000;

thread_local! {
   static SECTION: RefCell<Option<Marker>> = const { RefCell::new(None) };
   static HOOKS: RefCell<Vec<Listener>> = const { RefCell::new(Vec::new()) };
   static KNOWN: RefCell<HashMap<u64, Option<u64>>> = RefCell::new(HashMap::new());
   static LOOKING: RefCell<HashSet<u64>> = RefCell::new(HashSet::new());
}

async fn friends_since(user: u64) -> Option<u64> {
   let row = first_row(
      "SELECT json_extract(CAST(v AS TEXT), '$.type'), json_extract(CAST(v AS TEXT), '$.since') \
       FROM relationships WHERE k = ? LIMIT 1",
      vec![format!("{user:020}")],
   )
   .await;
   let kind = cell_text(row.first()).and_then(|kind| kind.parse::<i64>().ok());
   if kind != Some(FRIEND) {
      return None;
   }
   cell_text(row.get(1)).and_then(|since| iso_ms(&since))
}

fn forget(user: Option<u64>) {
   KNOWN.with_borrow_mut(|known| {
      match user {
         Some(user) => {
            known.remove(&user);
         },
         None => known.clear(),
      }
   });
   SECTION.with_borrow(|section| {
      if let Some(section) = section {
         section.refresh(user);
      }
   });
}

struct FriendsSince;

#[velacord_sdk::plugin(
   description: "Shows on your friends' profiles since when you have been friends, like Friends since 3 March 2021, 4 years",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for FriendsSince {
   async fn start() -> Result<(), String> {
      let section =
         marks::add_section(0u32, "Friends since", 0).map_err(|err| err.name().to_owned())?;
      SECTION.set(Some(section));
      let all = Only::ALL;
      let hooks = [
         Event::RelationshipAdd,
         Event::RelationshipUpdate,
         Event::RelationshipRemove,
      ]
      .into_iter()
      .filter_map(|event| events::listen(1u32, event, all).ok())
      .collect();
      HOOKS.set(hooks);
      Ok(())
   }

   fn draw(_tag: u32, id: u64) -> Option<Drawing> {
      if app::me() == Some(id) {
         return None;
      }
      let Some(known) = KNOWN.with_borrow(|known| known.get(&id).copied()) else {
         if LOOKING.with_borrow_mut(|looking| looking.insert(id)) {
            app::later(0u32, id);
         }
         return None;
      };
      let since = known?;
      let gone = app::clock().saturating_sub(since);
      let text = if gone < 86_400_000 {
         format!("{}, today", date(since))
      } else {
         format!("{}, {}", date(since), span(gone))
      };
      Some(Drawing {
         pieces: vec![Piece {
            text,
            color: None,
            symbols: Vec::new(),
         }],
         wash:   None,
      })
   }

   async fn later(_tag: u32, id: u64) {
      let since = friends_since(id).await;
      LOOKING.with_borrow_mut(|looking| looking.remove(&id));
      KNOWN.with_borrow_mut(|known| {
         if known.len() >= REMEMBERED {
            known.clear();
         }
         known.insert(id, since);
      });
      SECTION.with_borrow(|section| {
         if let Some(section) = section {
            section.refresh(Some(id));
         }
      });
   }

   async fn heard(_tag: u32, payload: &Heard) {
      let json = payload;
      let user = json.at("id").or_else(|| json.at("user_id")).and_then(|id| {
         id.as_text()
            .and_then(|text| text.parse().ok())
            .or_else(|| id.as_id())
      });
      forget(user);
   }
}
