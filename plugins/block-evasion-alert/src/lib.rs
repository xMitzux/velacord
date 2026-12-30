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
   names,
   screen,
   screen::Note,
   store,
   wording,
};

const FRIEND: u64 = 1;
const BLOCKED: u64 = 2;
const REQUEST_CAME_IN: u64 = 3;
const NOTIFIED_KEY: &str = "notified";
const NOTIFIED_LIMIT: usize = 500;

velacord_sdk::options! {
   messages = switch(on),
      "New direct messages",
      "Check people who message you and are not blocked";

   requests = switch(on),
      "Friend requests",
      "Check people who send you a friend request";

   pictures = switch(on),
      "Same profile picture",
      "Also warn when someone uses the exact same profile picture as a person you blocked";
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Load,
   Messages,
   RelationshipAdd,
   RelationshipUpdate,
   RelationshipRemove,
}

#[derive(Clone)]
struct Person {
   label:  String,
   names:  Vec<String>,
   avatar: Option<String>,
}

#[derive(Default)]
struct State {
   me:       Option<u64>,
   loaded:   bool,
   friends:  HashSet<u64>,
   blocked:  HashMap<u64, Person>,
   notified: Vec<u64>,
}

velacord_sdk::memory! {
   STATE: State;
}

#[derive(Clone, Copy)]
enum Contact {
   Message,
   Request,
}

fn person(id: u64, found: &names::Person) -> Person {
   let spellings = [&found.username, &found.global_name];
   let folded = spellings.into_iter().flatten().map(|name| fold(name));
   Person {
      label:  found.full().unwrap_or_else(|| format!("user {id}")),
      names:  folded.filter(|name| usable(name)).collect(),
      avatar: found.avatar.clone().and_then(wording::filled),
   }
}

fn load_notified() -> Vec<u64> {
   store::load::<Tree>(NOTIFIED_KEY)
      .map(|list| list.items().iter().filter_map(Tree::as_id).collect())
      .unwrap_or_default()
}

fn save_notified(list: &[u64]) {
   let json = format!(
      "[{}]",
      list
         .iter()
         .map(|id| format!("\"{id}\""))
         .collect::<Vec<_>>()
         .join(",")
   );
   if let Err(err) = store::write(NOTIFIED_KEY, &json) {
      app::warn(&format!("saving notified list: {}", err.name()));
   }
}

async fn load() {
   let Some(ties) = names::ties().await else {
      return;
   };
   let of = |kind| {
      ties
         .iter()
         .filter(move |tie| tie.kind == kind)
         .map(|tie| tie.user)
   };
   let mut blocked: HashMap<u64, Person> = of(names::BLOCKED)
      .map(|id| (id, person(id, &names::Person::default())))
      .collect();
   for found in names::people(&of(names::BLOCKED).collect::<Vec<_>>()).await {
      if let Some(id) = found.id {
         blocked.insert(id, person(id, &found));
      }
   }
   let friends = of(names::FRIEND).collect();
   STATE.with_borrow_mut(|state| {
      state.friends = friends;
      state.blocked = blocked;
      state.loaded = true;
   });
}

fn matching(candidate: &Person, pictures: bool) -> Option<(String, bool)> {
   STATE.with_borrow(|state| {
      for blocked in state.blocked.values() {
         if candidate
            .names
            .iter()
            .any(|name| blocked.names.contains(name))
         {
            return Some((blocked.label.clone(), false));
         }
      }
      if pictures && let Some(avatar) = &candidate.avatar {
         for blocked in state.blocked.values() {
            if blocked.avatar.as_ref() == Some(avatar) {
               return Some((blocked.label.clone(), true));
            }
         }
      }
      None
   })
}

fn check(id: u64, candidate: &Person, contact: Contact) {
   let options = Options::load();
   let wanted = match contact {
      Contact::Message => options.messages,
      Contact::Request => options.requests,
   };
   if !wanted {
      return;
   }
   let skip = STATE.with_borrow(|state| {
      !state.loaded
         || state.me == Some(id)
         || state.friends.contains(&id)
         || state.blocked.contains_key(&id)
         || state.notified.contains(&id)
   });
   if skip {
      return;
   }
   let Some((blocked, picture)) = matching(candidate, options.pictures) else {
      return;
   };
   let list = STATE.with_borrow_mut(|state| {
      state.notified.push(id);
      if state.notified.len() > NOTIFIED_LIMIT {
         let extra = state.notified.len() - NOTIFIED_LIMIT;
         state.notified.drain(..extra);
      }
      state.notified.clone()
   });
   save_notified(&list);
   let did = match contact {
      Contact::Message => "messaged you",
      Contact::Request => "sent you a friend request",
   };
   let reason = if picture {
      format!("They use the same profile picture as {blocked}, who you blocked.")
   } else {
      format!("Their name matches {blocked}, who you blocked.")
   };
   screen::notify(&Note::new(
      "Someone you blocked may be back",
      &format!(
         "{} {did}. {reason} It may be a new account made to get around your block.",
         candidate.label
      ),
   ));
}

fn relationship_user(json: &Tree) -> Option<u64> {
   json
      .id("id")
      .or_else(|| json.id("user_id"))
      .or_else(|| json.id("user/id"))
}

struct BlockEvasionAlert;

#[velacord_sdk::plugin(
   tags: Hook,
   options: Options,
   description: "Warns you when someone who messages you or sends a friend request looks like a person you blocked",
   version: "1.0.1",
   author: "Velacord",
   warning: "Keeps the IDs of people it already warned you about on this PC",
)]
impl Plugin for BlockEvasionAlert {
   async fn start() -> Result<(), String> {
      events::watch([
         (Hook::Messages, Event::MessageCreate),
         (Hook::RelationshipAdd, Event::RelationshipAdd),
         (Hook::RelationshipUpdate, Event::RelationshipUpdate),
         (Hook::RelationshipRemove, Event::RelationshipRemove),
      ]);
      let notified = load_notified();
      STATE.with_borrow_mut(|state| {
         state.me = app::me();
         state.notified = notified;
      });
      app::later(Hook::Load, 0);
      Ok(())
   }

   async fn later(tag: Hook, _id: u64) {
      if tag == Hook::Load {
         load().await;
      }
   }

   async fn heard(tag: Hook, payload: &Heard) {
      let json = payload;
      match tag {
         Hook::Messages => {
            if payload.guild().is_some() || json.guild().is_some() {
               return;
            }
            let Some(author) = json.at("author") else {
               return;
            };
            let Some(id) = author.id("id") else {
               return;
            };
            if author.truth("bot") == Some(true) {
               return;
            }
            check(
               id,
               &person(id, &author.read().unwrap_or_default()),
               Contact::Message,
            );
         },
         Hook::RelationshipAdd | Hook::RelationshipUpdate => {
            let Some(id) = relationship_user(&json) else {
               return;
            };
            let kind = json.id("type");
            let user = json.at("user");
            match kind {
               Some(BLOCKED) => {
                  let known = STATE.with_borrow(|state| state.blocked.get(&id).cloned());
                  let found = user
                     .as_ref()
                     .map(|user| person(id, &user.read().unwrap_or_default()))
                     .or(known)
                     .unwrap_or_else(|| person(id, &names::Person::default()));
                  STATE.with_borrow_mut(|state| {
                     state.friends.remove(&id);
                     state.blocked.insert(id, found);
                  });
               },
               Some(FRIEND) => {
                  STATE.with_borrow_mut(|state| {
                     state.blocked.remove(&id);
                     state.friends.insert(id);
                  });
               },
               Some(REQUEST_CAME_IN) => {
                  STATE.with_borrow_mut(|state| {
                     state.blocked.remove(&id);
                  });
                  if tag == Hook::RelationshipAdd
                     && let Some(user) = user
                  {
                     check(
                        id,
                        &person(id, &user.read().unwrap_or_default()),
                        Contact::Request,
                     );
                  }
               },
               Some(_) => {
                  STATE.with_borrow_mut(|state| {
                     state.blocked.remove(&id);
                  });
               },
               None => {},
            }
         },
         Hook::RelationshipRemove => {
            let Some(id) = relationship_user(&json) else {
               return;
            };
            STATE.with_borrow_mut(|state| {
               state.blocked.remove(&id);
               state.friends.remove(&id);
            });
         },
         Hook::Load => {},
      }
   }
}
