use std::{
   cell::RefCell,
   collections::{
      HashMap,
      HashSet,
   },
   mem,
};

use crate::{
   FromJson,
   Tree,
   app,
   clock::MINUTE,
   data::Kind,
   names::{
      self,
      FRIEND,
      Person,
   },
   wording::filled,
};

pub const EVENTS: [&str; 7] = [
   "PRESENCES_REPLACE",
   "PRESENCE_UPDATE",
   "READY",
   "READY_SUPPLEMENTAL",
   "RELATIONSHIP_ADD",
   "RELATIONSHIP_REMOVE",
   "SESSIONS_REPLACE",
];

pub const PLAYING: i64 = 0;
pub const STREAMING: i64 = 1;
pub const LISTENING: i64 = 2;
pub const WATCHING: i64 = 3;
pub const CUSTOM: i64 = 4;
pub const COMPETING: i64 = 5;

const FRESH: u64 = 3 * MINUTE;
const KEPT: usize = 5000;

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Act {
   pub kind:    i64,
   pub name:    String,
   pub details: Option<String>,
   pub state:   Option<String>,
   pub started: Option<u64>,
   pub url:     Option<String>,
}

#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub struct Presence {
   pub status: String,
   pub acts:   Vec<Act>,
   pub custom: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Seen {
   pub user:    u64,
   pub before:  Option<Presence>,
   pub after:   Presence,
   pub seeding: bool,
}

#[derive(FromJson)]
struct Start {
   start: Option<u64>,
   #[json(name = "start")]
   rough: Option<f64>,
}

#[derive(FromJson)]
struct Emoji {
   name: Option<String>,
}

#[derive(FromJson)]
struct Activity {
   #[json(name = "type")]
   kind:       Option<i64>,
   name:       Option<String>,
   details:    Option<String>,
   state:      Option<String>,
   url:        Option<String>,
   emoji:      Option<Emoji>,
   timestamps: Option<Start>,
}

#[derive(Default, FromJson)]
struct Heard {
   session_id: Option<String>,
   user_id:    Option<u64>,
   user:       Option<Person>,
   status:     Option<String>,
   #[json(usual)]
   activities: Vec<Activity>,
}

#[derive(FromJson)]
struct Relation {
   #[json(name = "type")]
   kind:    Option<i64>,
   id:      Option<u64>,
   user_id: Option<u64>,
   user:    Option<Person>,
}

#[derive(Default, FromJson)]
struct Ready {
   relationships: Option<Vec<Relation>>,
   sessions:      Option<Vec<Heard>>,
   #[json(usual)]
   presences:     Vec<Heard>,
}

#[derive(FromJson)]
struct Merged {
   #[json(usual)]
   friends: Vec<Heard>,
}

#[derive(FromJson)]
struct Supplement {
   merged_presences: Option<Merged>,
}

fn away(status: &str) -> bool {
   matches!(status, "offline" | "invisible")
}

impl Act {
   #[must_use]
   pub fn fresh(&self) -> bool {
      let running = |started| app::clock().saturating_sub(started);
      self.started.is_none_or(|started| running(started) < FRESH)
   }

   #[must_use]
   pub fn same(&self, other: &Self) -> bool {
      (self.kind, &self.name) == (other.kind, &other.name)
   }
}

impl Presence {
   fn of(heard: Heard) -> Self {
      let mut presence = Self {
         status: heard.status.and_then(filled).unwrap_or_default(),
         ..Self::default()
      };
      if away(&presence.status) {
         return presence;
      }
      for activity in heard.activities {
         let kind = activity.kind.unwrap_or(PLAYING);
         let state = activity.state.and_then(filled);
         if kind == CUSTOM {
            let emoji = activity.emoji.and_then(|emoji| emoji.name.and_then(filled));
            let emoji = emoji.filter(|emoji| emoji.chars().nth(2).is_none());
            let parts: Vec<String> = emoji.into_iter().chain(state).collect();
            presence.custom = filled(parts.join(" "));
         } else if let Some(name) = activity.name.and_then(filled) {
            let started = activity.timestamps;
            presence.acts.push(Act {
               kind,
               name,
               details: activity.details.and_then(filled),
               state,
               started: started.and_then(|at| at.start.or(at.rough.map(|at| at as u64))),
               url: activity.url.and_then(filled),
            });
         }
      }
      presence
   }

   #[must_use]
   pub fn online(&self) -> bool {
      !self.status.is_empty() && !away(&self.status)
   }

   fn first(&self, kind: i64) -> Option<&Act> {
      self.acts.iter().find(|act| act.kind == kind)
   }

   #[must_use]
   pub fn game(&self) -> Option<&Act> {
      self.first(PLAYING)
   }

   #[must_use]
   pub fn listening(&self) -> Option<&Act> {
      self.first(LISTENING)
   }

   #[must_use]
   pub fn has(&self, act: &Act) -> bool {
      self.acts.iter().any(|known| known.same(act))
   }

   fn only_here(&self, other: &Self) -> Vec<Act> {
      let acts = self.acts.iter().filter(|act| !other.has(act));
      acts.cloned().collect()
   }
}

impl Seen {
   #[must_use]
   pub fn started(&self) -> Vec<Act> {
      match &self.before {
         Some(before) => self.after.only_here(before),
         None => self.after.acts.clone(),
      }
   }

   #[must_use]
   pub fn stopped(&self) -> Vec<Act> {
      let before = self.before.as_ref();
      before.map_or_else(Vec::new, |before| before.only_here(&self.after))
   }

   #[must_use]
   pub fn known_before(&self) -> bool {
      self.before.is_some() || seeded()
   }
}

#[derive(Default)]
struct Circle {
   friends: Option<HashSet<u64>>,
   extra:   HashSet<u64>,
   people:  HashMap<u64, Presence>,
   others:  HashMap<u64, Presence>,
   mine:    Option<Presence>,
   seen:    Vec<Seen>,
   seeded:  bool,
   me:      Option<u64>,
}

impl Circle {
   fn follows(&self, user: u64) -> bool {
      let friend = self.friends.as_ref().is_none_or(|all| all.contains(&user));
      (friend || self.extra.contains(&user)) && self.me != Some(user)
   }

   fn hear(&mut self, heard: Heard, seeding: bool) {
      let person = heard.user.as_ref().and_then(|person| person.id);
      let Some(user) = heard.user_id.or(person).filter(|user| self.follows(*user)) else {
         return;
      };
      if let Some(name) = heard.user.as_ref().and_then(Person::name) {
         names::learn(user, &name);
      }
      let after = Presence::of(heard);
      let before = if after.online() {
         if self.people.len() >= KEPT && !self.people.contains_key(&user) {
            self.people.clear();
         }
         self.people.insert(user, after.clone())
      } else {
         self.people.remove(&user)
      };
      let news = match &before {
         Some(before) => *before != after,
         None => after.online(),
      };
      if news {
         self.seen.push(Seen {
            user,
            before,
            after,
            seeding,
         });
      }
   }

   fn seed(&mut self, list: Vec<Heard>) {
      for heard in list {
         let person = heard.user.as_ref().and_then(|person| person.id);
         match heard.user_id.or(person) {
            Some(user) if !self.follows(user) => self.set_aside(user, Presence::of(heard)),
            _ => self.hear(heard, true),
         }
      }
   }

   fn set_aside(&mut self, user: u64, presence: Presence) {
      if !presence.online() {
         self.others.remove(&user);
      } else if self.others.len() < KEPT || self.others.contains_key(&user) {
         self.others.insert(user, presence);
      }
   }

   fn befriend(&mut self, friends: HashSet<u64>) {
      self.friends = Some(friends);
      let others = mem::take(&mut self.others);
      let known = others.into_iter().chain(mem::take(&mut self.people));
      for (user, presence) in known {
         if self.follows(user) {
            self.people.insert(user, presence);
         } else {
            self.set_aside(user, presence);
         }
      }
   }

   fn sign_in(&mut self, ready: Ready, is_me: bool) {
      if is_me {
         if let Some(relations) = ready.relationships {
            self.read_friends(relations);
         }
         if let Some(sessions) = ready.sessions {
            self.read_mine(sessions);
         }
      }
      self.seed(ready.presences);
   }

   fn read_friends(&mut self, relations: Vec<Relation>) {
      let friends = relations.into_iter().filter(|one| one.kind == Some(FRIEND));
      let friends = friends.filter_map(|one| {
         let id = one.id.or(one.user_id).or_else(|| one.user.as_ref()?.id)?;
         if let Some(name) = one.user.as_ref().and_then(Person::name) {
            names::learn(id, &name);
         }
         Some(id)
      });
      let friends = friends.collect();
      self.befriend(friends);
   }

   fn read_mine(&mut self, mut sessions: Vec<Heard>) {
      let all = |one: &Heard| one.session_id.as_deref() == Some("all");
      let at = sessions.iter().position(all).unwrap_or(0);
      let mine = (at < sessions.len()).then(|| sessions.swap_remove(at));
      self.mine = mine.map(Presence::of);
   }
}

thread_local! {
   static CIRCLE: RefCell<Circle> = RefCell::default();
}

pub fn handle(event: &str, json: &Tree) -> Vec<Seen> {
   CIRCLE.with_borrow_mut(|circle| {
      circle.me = app::me();
      match event {
         "PRESENCE_UPDATE" => {
            let user = json.id("user_id").or_else(|| json.id("user/id"));
            if user.is_some_and(|user| circle.follows(user))
               && let Some(heard) = json.read()
            {
               circle.hear(heard, false);
            }
         },
         "PRESENCES_REPLACE" => {
            circle.seed(json.read().unwrap_or_default());
            circle.seeded = true;
         },
         "READY" => {
            if let Some(ready) = json.read() {
               circle.sign_in(ready, !app::is_other_login(json));
            }
         },
         "READY_SUPPLEMENTAL" => {
            let more = json
               .read()
               .and_then(|more: Supplement| more.merged_presences);
            circle.seed(more.map(|merged| merged.friends).unwrap_or_default());
            circle.seeded = true;
         },
         "SESSIONS_REPLACE" if json.sort() == Kind::List => {
            circle.read_mine(json.read().unwrap_or_default());
         },
         "RELATIONSHIP_ADD" => {
            if let Some(Relation {
               kind: Some(FRIEND),
               id: Some(id),
               user,
               ..
            }) = json.read()
            {
               if let Some(name) = user.as_ref().and_then(Person::name) {
                  names::learn(id, &name);
               }
               circle.friends.as_mut().map(|friends| friends.insert(id));
            }
         },
         "RELATIONSHIP_REMOVE" => {
            if let (Some(id), Some(friends)) = (json.id("id"), &mut circle.friends) {
               friends.remove(&id);
            }
         },
         _ => {},
      }
      mem::take(&mut circle.seen)
   })
}

pub async fn load() {
   if !loaded()
      && let Some(friends) = names::friends().await
      && !loaded()
   {
      CIRCLE.with_borrow_mut(|circle| circle.befriend(friends));
   }
}

pub async fn switched() {
   if let Some(friends) = names::friends().await {
      CIRCLE.with_borrow_mut(|circle| {
         circle.me = app::me();
         circle.befriend(friends);
      });
   }
}

#[must_use]
pub fn loaded() -> bool {
   CIRCLE.with_borrow(|circle| circle.friends.is_some())
}

#[must_use]
pub fn seeded() -> bool {
   CIRCLE.with_borrow(|circle| circle.seeded)
}

#[must_use]
pub fn is_friend(user: u64) -> bool {
   CIRCLE.with_borrow(|circle| {
      let friends = circle.friends.as_ref();
      friends.is_some_and(|friends| friends.contains(&user))
   })
}

#[must_use]
pub fn all() -> HashSet<u64> {
   CIRCLE.with_borrow(|circle| circle.friends.clone().unwrap_or_default())
}

pub fn also_follow(users: HashSet<u64>) {
   CIRCLE.with_borrow_mut(|circle| circle.extra = users);
}

#[must_use]
pub fn everyone() -> Vec<(u64, Presence)> {
   CIRCLE.with_borrow(|circle| {
      let people = circle.people.iter();
      people
         .map(|(user, presence)| (*user, presence.clone()))
         .collect()
   })
}

#[must_use]
pub fn mine() -> Option<Presence> {
   CIRCLE.with_borrow(|circle| circle.mine.clone())
}

#[cfg(test)]
mod tests {
   use super::*;

   fn activity(kind: i64, name: &str, state: &str) -> Activity {
      Activity {
         kind:       Some(kind),
         name:       Some(name.to_owned()),
         details:    None,
         state:      Some(state.to_owned()),
         url:        None,
         emoji:      None,
         timestamps: None,
      }
   }

   fn heard(user: u64, status: &str, activities: Vec<Activity>) -> Heard {
      Heard {
         user_id: Some(user),
         status: Some(status.to_owned()),
         activities,
         ..Heard::default()
      }
   }

   #[test]
   fn a_game_starts_and_stops_once() {
      let mut circle = Circle::default();
      circle.hear(
         heard(1, "online", vec![activity(PLAYING, "Chess", " ")]),
         false,
      );
      circle.hear(
         heard(1, "idle", vec![activity(PLAYING, "Chess", "Move 4")]),
         false,
      );
      circle.hear(heard(1, "offline", Vec::new()), false);
      circle.hear(heard(1, "offline", Vec::new()), false);
      let started: Vec<usize> = circle.seen.iter().map(|one| one.started().len()).collect();
      let stopped: Vec<usize> = circle.seen.iter().map(|one| one.stopped().len()).collect();
      assert_eq!((started, stopped), (vec![1, 0, 0], vec![0, 0, 1]));
      assert_eq!(circle.seen[0].after.game().unwrap().state, None);
      assert!(circle.people.is_empty());
   }

   #[test]
   fn a_custom_status_is_no_activity() {
      let status = |emoji: &str, words: &str| {
         let mut custom = activity(CUSTOM, "Custom Status", words);
         custom.emoji = Some(Emoji {
            name: Some(emoji.to_owned()),
         });
         let presence = Presence::of(heard(1, "dnd", vec![custom]));
         assert!(presence.acts.is_empty());
         presence.custom
      };
      assert_eq!(
         status("\u{2615}", "back soon").as_deref(),
         Some("\u{2615} back soon")
      );
      assert_eq!(
         status("server_emoji", "back soon").as_deref(),
         Some("back soon")
      );
      assert_eq!(status("\u{2615}", "").as_deref(), Some("\u{2615}"));
      assert_eq!(status("", " "), None);
   }

   #[test]
   fn only_friends_and_chosen_people_are_followed() {
      let mut circle = Circle {
         me: Some(9),
         ..Circle::default()
      };
      circle.seed(vec![
         heard(1, "online", Vec::new()),
         heard(2, "online", Vec::new()),
         heard(3, "online", Vec::new()),
         heard(9, "online", Vec::new()),
      ]);
      assert_eq!(circle.seen.len(), 3);
      circle.extra.insert(3);
      circle.befriend(HashSet::from([1]));
      let mut left: Vec<u64> = circle.people.keys().copied().collect();
      left.sort_unstable();
      assert_eq!(left, [1, 3]);
      circle.hear(heard(2, "idle", Vec::new()), false);
      assert_eq!(circle.seen.len(), 3);
   }

   #[test]
   fn another_account_signing_in_keeps_the_friends() {
      let relation = |id: u64| {
         Relation {
            kind:    Some(FRIEND),
            id:      Some(id),
            user_id: None,
            user:    None,
         }
      };
      let login = |friends: &[u64]| {
         Ready {
            relationships: Some(friends.iter().copied().map(relation).collect()),
            ..Ready::default()
         }
      };
      let online = |circle: &Circle| {
         let mut online: Vec<u64> = circle.people.keys().copied().collect();
         online.sort_unstable();
         online
      };
      let mut circle = Circle::default();
      circle.sign_in(login(&[1, 2]), true);
      circle.seed(vec![
         heard(1, "online", Vec::new()),
         heard(2, "offline", Vec::new()),
      ]);
      circle.sign_in(login(&[]), false);
      circle.seed(vec![heard(7, "idle", Vec::new())]);
      assert_eq!(circle.friends, Some(HashSet::from([1, 2])));
      assert_eq!(online(&circle), [1]);
      assert_eq!(circle.seen.len(), 1);
      circle.befriend(HashSet::from([7]));
      assert_eq!(online(&circle), [7]);
      circle.befriend(HashSet::from([1, 2]));
      assert_eq!(online(&circle), [1]);
      assert_eq!(circle.seen.len(), 1);
   }

   #[test]
   fn the_own_status_comes_from_all_devices_together() {
      let session = |id: &str, status: &str| {
         Heard {
            session_id: Some(id.to_owned()),
            status: Some(status.to_owned()),
            ..Heard::default()
         }
      };
      let mut circle = Circle::default();
      circle.read_mine(vec![session("a1", "idle"), session("all", "dnd")]);
      assert_eq!(circle.mine.as_ref().unwrap().status, "dnd");
      circle.read_mine(vec![session("a1", "idle")]);
      assert_eq!(circle.mine.as_ref().unwrap().status, "idle");
      circle.read_mine(Vec::new());
      assert_eq!(circle.mine, None);
   }
}
