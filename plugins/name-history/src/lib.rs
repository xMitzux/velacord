use std::collections::HashMap;

use velacord_sdk::{
   FromJson,
   ToJson,
   Tree,
   app,
   clock::Moment,
   data::Kind,
   events,
   events::{
      Event,
      Heard,
   },
   marks,
   marks::{
      Drawing,
      Marker,
   },
   store,
};

const MOST_PEOPLE: usize = 20_000;
const MOST_NAMES: usize = 12;
#[derive(Clone, Copy, PartialEq, Eq, FromJson, ToJson)]
enum NameKind {
   #[json(name = "u")]
   Username,
   #[json(name = "d")]
   DisplayName,
}

#[derive(Clone, FromJson, ToJson)]
struct Seen {
   #[json(name = "k")]
   kind:  NameKind,
   #[json(name = "n")]
   name:  String,
   #[json(name = "t", usual)]
   since: u64,
}

#[derive(Default)]
struct State {
   known:   HashMap<u64, Vec<Seen>>,
   people:  usize,
   section: Option<Marker>,
}

velacord_sdk::memory! {
   STATE: State;
}

fn storage_key(user: u64) -> String {
   format!("u{user}")
}

fn load(user: u64) -> Option<Vec<Seen>> {
   store::load(&storage_key(user))
}

fn latest(names: &[Seen], kind: NameKind) -> Option<&str> {
   names
      .iter()
      .rev()
      .find(|seen| seen.kind == kind)
      .map(|seen| seen.name.as_str())
}

fn history_of(user: u64) -> Option<Vec<Seen>> {
   if let Some(names) = STATE.with_borrow(|state| state.known.get(&user).cloned()) {
      return Some(names);
   }
   let names = load(user)?;
   STATE.with_borrow_mut(|state| state.known.insert(user, names.clone()));
   Some(names)
}

fn note(user: u64, username: Option<String>, display: Option<String>) {
   if Some(user) == app::me() {
      return;
   }
   let stored = history_of(user);
   let is_new = stored.is_none();
   if is_new && STATE.with_borrow(|state| state.people >= MOST_PEOPLE) {
      return;
   }
   let mut names = stored.unwrap_or_default();
   let mut changed = false;
   let at = app::clock();
   for (kind, value) in [
      (NameKind::Username, username),
      (NameKind::DisplayName, display),
   ] {
      let Some(value) = value.filter(|value| !value.trim().is_empty()) else {
         continue;
      };
      if latest(&names, kind) != Some(value.as_str()) {
         names.push(Seen {
            kind,
            name: value,
            since: at,
         });
         changed = true;
      }
   }
   if !changed {
      return;
   }
   while names.len() > MOST_NAMES {
      names.remove(0);
   }
   store::keep(&storage_key(user), &names);
   STATE.with_borrow_mut(|state| {
      if is_new {
         state.people += 1;
      }
      state.known.insert(user, names);
      if !is_new && let Some(section) = state.section.as_ref() {
         section.refresh(Some(user));
      }
   });
}

fn field_with_text(object: &Tree, key: &str) -> Option<String> {
   object
      .field(key)
      .filter(|value| value.sort() == Kind::Text)
      .and_then(|value| value.as_text())
}

fn read_user(user: &Tree) {
   let Some(id) = user.at("id").and_then(|id| {
      id.as_text()
         .and_then(|id| id.parse().ok())
         .or_else(|| id.as_id())
   }) else {
      return;
   };
   if user.truth("bot") == Some(true) {
      return;
   }
   let username = field_with_text(user, "username");
   if username.is_none() {
      return;
   }
   note(id, username, field_with_text(user, "global_name"));
}

fn date(at: u64) -> String {
   Moment::utc(at).date().short()
}

fn past_line(names: &[Seen], kind: NameKind, label: &str) -> Option<String> {
   let of_kind = names
      .iter()
      .filter(|seen| seen.kind == kind)
      .collect::<Vec<_>>();
   if of_kind.len() < 2 {
      return None;
   }
   let past = of_kind
      .windows(2)
      .rev()
      .map(|pair| format!("{} (until {})", pair[0].name, date(pair[1].since)))
      .collect::<Vec<_>>()
      .join(", ");
   Some(format!("{label}: {past}"))
}

struct NameHistory;

#[velacord_sdk::plugin(
   description: "Remembers the names people used before and shows them on their profile",
   version: "1.0.2",
   author: "Velacord",
   warning: "Saves the names of people you come across on this PC",
)]
impl Plugin for NameHistory {
   async fn start() -> Result<(), String> {
      if !events::watch(
         [
            Event::MessageCreate.name(),
            Event::GuildMemberUpdate.name(),
            Event::RelationshipAdd.name(),
            Event::RelationshipUpdate.name(),
            "PRESENCE_UPDATE",
         ]
         .map(|event| (0u32, event)),
      ) {
         return Err("no events to learn names from".to_owned());
      }
      let section =
         marks::add_section(0u32, "Past names", 50).map_err(|err| err.name().to_owned())?;
      let people = store::keys()
         .iter()
         .filter(|key| key.starts_with('u'))
         .count();
      STATE.with_borrow_mut(|state| {
         state.section = Some(section);
         state.people = people;
      });
      Ok(())
   }

   async fn heard(_tag: u32, payload: &Heard) {
      let json = payload;
      for key in ["author", "user"] {
         if let Some(user) = json.field(key).filter(|user| user.sort() == Kind::Object) {
            read_user(&user);
         }
      }
   }

   fn draw(_tag: u32, id: u64) -> Option<Drawing> {
      let names = history_of(id)?;
      let lines = [
         past_line(&names, NameKind::DisplayName, "Display names"),
         past_line(&names, NameKind::Username, "Usernames"),
      ]
      .into_iter()
      .flatten()
      .collect::<Vec<_>>();
      if lines.is_empty() {
         return None;
      }
      Some(Drawing::words(lines.join("\n"), None))
   }
}
