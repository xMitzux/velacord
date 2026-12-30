use velacord_sdk::{
   Hold,
   app,
   clock,
   events,
   events::{
      Event,
      Heard,
      Only,
   },
   marks::{
      Drawing,
      Notes,
   },
   past,
};

const FRIEND: i64 = 1;

velacord_sdk::memory! {
   DATES: Notes<u64>;
}

async fn friends_since(user: u64) -> Option<u64> {
   let row = past::first(
      "SELECT json_extract(CAST(v AS TEXT), '$.type'), json_extract(CAST(v AS TEXT), '$.since') \
       FROM relationships WHERE k = ? LIMIT 1",
      vec![format!("{user:020}")],
   )
   .await;
   let kind = row.number::<i64>(0);
   if kind != Some(FRIEND) {
      return None;
   }
   row.text(1).and_then(|since| clock::read(&since))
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
      let placed = DATES.with_borrow_mut(|dates| dates.draws_section(0u32, "Friends since", 0));
      placed.map_err(|err| err.name().to_owned())?;
      let all = Only::ALL;
      for event in [
         Event::RelationshipAdd,
         Event::RelationshipUpdate,
         Event::RelationshipRemove,
      ] {
         events::listen(1u32, event, all).offer("the entry stays away");
      }
      Ok(())
   }

   fn draw(_tag: u32, id: u64) -> Option<Drawing> {
      if app::me() == Some(id) {
         return None;
      }
      let since = DATES.with_borrow_mut(|dates| dates.of(id, 0u32).copied())?;
      let gone = app::clock().saturating_sub(since);
      let text = if gone < 86_400_000 {
         format!("{}, today", clock::long_date(since))
      } else {
         format!("{}, {}", clock::long_date(since), clock::words(gone))
      };
      Some(Drawing::words(text, None))
   }

   async fn later(_tag: u32, id: u64) {
      let since = friends_since(id).await;
      DATES.with_borrow_mut(|dates| dates.set(id, since));
   }

   async fn heard(_tag: u32, payload: &Heard) {
      let user = payload.id("id").or_else(|| payload.id("user_id"));
      DATES.with_borrow_mut(|dates| {
         match user {
            Some(user) => {
               dates.forget(user);
               dates.redraw(Some(user));
            },
            None => dates.start_over(),
         }
      });
   }
}
