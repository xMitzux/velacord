mod fold;

use std::collections::{
   HashMap,
   HashSet,
};

use fold::{
   fold,
   usable,
};
use velacord_sdk::{
   Tree,
   app,
   events,
   events::{
      Event,
      Heard,
   },
   marks,
   marks::{
      Drawing,
      Marker,
      Place,
   },
   names,
   rest,
   rest::{
      Endpoint,
      Method,
      Request,
      Route,
   },
   stay,
};

const CHECKED_LIMIT: usize = 20_000;
const TAG_TEXT: &str = "LOOKALIKE";
const TAG_COLOR: u32 = 0xFFF2_6B1D;
const LOAD_RETRY_MS: u64 = 2_000;
const SWEEP_MS: u32 = 1_000;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Author,
   Load,
   Friends,
   Messages,
   MessagesGet,
   RelationshipAdd,
   RelationshipUpdate,
   RelationshipRemove,
}

#[derive(Default)]
struct State {
   me:        Option<u64>,
   friends:   HashSet<u64>,
   names:     HashMap<String, u64>,
   lookalike: HashSet<u64>,
   checked:   HashSet<u64>,
   pending:   Vec<u64>,
   queued:    HashSet<u64>,
   asked:     u64,
   decorator: Option<Marker>,
}

velacord_sdk::memory! {
   STATE: State;
}

fn invalidate(user: Option<u64>) {
   STATE.with_borrow(|state| {
      if let Some(decorator) = &state.decorator {
         decorator.refresh(user);
      }
   });
}

async fn load_friends() {
   let Some(friends) = names::friends().await else {
      return;
   };
   let mut spellings = HashMap::new();
   for person in names::people(&friends.iter().copied().collect::<Vec<_>>()).await {
      let Some(id) = person.id else {
         continue;
      };
      let folded = [person.username, person.global_name];
      let folded = folded.into_iter().flatten().map(|name| fold(&name));
      spellings.extend(folded.filter(|name| usable(name)).map(|name| (name, id)));
   }
   STATE.with_borrow_mut(|state| {
      state.friends = friends;
      state.names = spellings;
      state.lookalike.clear();
      state.checked.clear();
   });
   invalidate(None);
}

fn judge(user: u64, names: &[String]) {
   let changed = STATE.with_borrow_mut(|state| {
      if state.checked.len() >= CHECKED_LIMIT {
         state.checked.clear();
         state.lookalike.clear();
      }
      state.checked.insert(user);
      if state.friends.contains(&user) || state.me == Some(user) {
         return false;
      }
      let copies = names.iter().any(|name| {
         let folded = fold(name);
         usable(&folded)
            && state
               .names
               .get(&folded)
               .is_some_and(|friend| *friend != user)
      });
      if copies {
         state.lookalike.insert(user)
      } else {
         state.lookalike.remove(&user)
      }
   });
   if changed {
      invalidate(Some(user));
   }
}

fn learn_message(message: &Tree) {
   let Some(author) = message.at("author") else {
      return;
   };
   let Some(id) = author.id("id") else {
      return;
   };
   let mut names = ["username", "global_name"]
      .iter()
      .filter_map(|key| author.text(key))
      .collect::<Vec<_>>();
   if let Some(nick) = message.text("member/nick") {
      names.push(nick);
   }
   judge(id, &names);
}

async fn load_user(user: u64) {
   let person = names::profile(user).await.unwrap_or_default();
   let spellings = [person.username, person.global_name];
   judge(user, &spellings.into_iter().flatten().collect::<Vec<_>>());
}

fn stale(state: &State) -> bool {
   state.asked == 0 || app::clock().saturating_sub(state.asked) > LOAD_RETRY_MS
}

fn ask_load(state: &mut State) {
   if stale(state) {
      state.asked = app::clock().max(1);
      app::later(Hook::Load, 0);
   }
}

async fn drain() {
   loop {
      let batch = STATE.with_borrow_mut(|state| {
         let batch = std::mem::take(&mut state.pending);
         state.asked = if batch.is_empty() {
            0
         } else {
            app::clock().max(1)
         };
         batch
      });
      if batch.is_empty() {
         return;
      }
      for user in batch {
         load_user(user).await;
         STATE.with_borrow_mut(|state| state.queued.remove(&user));
      }
   }
}

struct ImpostorTags;

#[velacord_sdk::plugin(
   tags: Hook,
   description: "Puts a LOOKALIKE tag next to people in chat whose name copies one of your friends but who are a different account",
   version: "1.0.1",
   author: "Velacord",
)]
impl Plugin for ImpostorTags {
   async fn start() -> Result<(), String> {
      events::watch([
         (Hook::Messages, Event::MessageCreate),
         (Hook::RelationshipAdd, Event::RelationshipAdd),
         (Hook::RelationshipUpdate, Event::RelationshipUpdate),
         (Hook::RelationshipRemove, Event::RelationshipRemove),
      ]);
      stay(rest::follow(
         Hook::MessagesGet,
         &Route::to(Endpoint::Messages).only(Method::Get),
      ));
      let decorator = match marks::add(Hook::Author, Place::AuthorName, 0) {
         Ok(decorator) => Some(decorator),
         Err(err) => {
            app::note(&format!("no tags next to names: {}", err.name()));
            None
         },
      };
      STATE.with_borrow_mut(|state| {
         state.me = app::me();
         state.decorator = decorator;
      });
      app::later(Hook::Friends, 0);
      Ok(())
   }

   fn draw(tag: Hook, id: u64) -> Option<Drawing> {
      if tag != Hook::Author {
         return None;
      }
      let shown = STATE.with_borrow_mut(|state| {
         if state.lookalike.contains(&id) {
            return true;
         }
         if !state.names.is_empty()
            && !state.checked.contains(&id)
            && !state.friends.contains(&id)
            && state.me != Some(id)
            && state.queued.insert(id)
         {
            state.pending.push(id);
            ask_load(state);
         }
         false
      });
      shown.then(|| Drawing::words(TAG_TEXT, TAG_COLOR))
   }

   async fn later(tag: Hook, _id: u64) {
      match tag {
         Hook::Friends => {
            load_friends().await;
            loop {
               app::sleep(SWEEP_MS).await;
               if STATE.with_borrow(|state| !state.pending.is_empty() && stale(state)) {
                  drain().await;
               }
            }
         },
         Hook::Load => drain().await,
         _ => {},
      }
   }

   async fn heard(tag: Hook, payload: &Heard) {
      match tag {
         Hook::Messages => learn_message(payload),
         Hook::RelationshipAdd | Hook::RelationshipUpdate | Hook::RelationshipRemove => {
            load_friends().await;
         },
         _ => {},
      }
   }

   async fn answered(_tag: Hook, _request: Request, status: u16, body: &Tree) {
      if !(200..300).contains(&status) {
         return;
      }
      for message in body.items() {
         learn_message(&message);
      }
   }
}
