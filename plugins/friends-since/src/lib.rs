mod cache;
mod clock;

use std::{
   cell::RefCell,
   collections::{
      HashMap,
      HashSet,
   },
};

use velacord::plugin::{
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::{
      current_user,
      defer,
      now,
   },
   ui::{
      Decorator,
      Piece,
      Rendered,
      add_profile_section,
   },
};
use velacord_sdk::Event;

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
   static SECTION: RefCell<Option<Decorator>> = const { RefCell::new(None) };
   static HOOKS: RefCell<Vec<Subscription>> = const { RefCell::new(Vec::new()) };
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
   KNOWN.with_borrow_mut(|known| match user {
      Some(user) => {
         known.remove(&user);
      },
      None => known.clear(),
   });
   SECTION.with_borrow(|section| {
      if let Some(section) = section {
         section.invalidate(user);
      }
   });
}

struct FriendsSince;

#[velacord_sdk::plugin(
   grants: [gateway],
   description: "Shows on your friends' profiles since when you have been friends, like Friends since 3 March 2021, 4 years",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for FriendsSince {
   async fn init() -> Result<(), String> {
      let section = add_profile_section(0, "Friends since", 0).map_err(|err| err.name().to_owned())?;
      SECTION.set(Some(section));
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let hooks = [Event::RelationshipAdd, Event::RelationshipUpdate, Event::RelationshipRemove]
         .into_iter()
         .filter_map(|event| subscribe(1, event.name(), all).ok())
         .collect();
      HOOKS.set(hooks);
      Ok(())
   }

   fn render(_tag: u32, id: u64) -> Option<Rendered> {
      if current_user() == Some(id) {
         return None;
      }
      let Some(known) = KNOWN.with_borrow(|known| known.get(&id).copied()) else {
         if LOOKING.with_borrow_mut(|looking| looking.insert(id)) {
            defer(0, id);
         }
         return None;
      };
      let since = known?;
      let gone = now().saturating_sub(since);
      let text = if gone < 86_400_000 {
         format!("{}, today", date(since))
      } else {
         format!("{}, {}", date(since), span(gone))
      };
      Some(Rendered {
         pieces: vec![Piece {
            text,
            color: None,
            icons: Vec::new(),
         }],
         tint:   None,
      })
   }

   async fn deferred(_tag: u32, id: u64) {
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
            section.invalidate(Some(id));
         }
      });
   }

   async fn gateway_event(_tag: u32, payload: &Payload) {
      let json = payload.json();
      let user = json
         .get("id")
         .or_else(|| json.get("user_id"))
         .and_then(|id| id.text().and_then(|text| text.parse().ok()).or_else(|| id.unsigned()));
      forget(user);
   }
}
