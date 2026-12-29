use std::{
   cell::RefCell,
   collections::BTreeMap,
};

use velacord_sdk::{
   Tree,
   app,
   events::{
      self,
      Event,
      Heard,
      Listener,
      Only,
   },
   lists::{
      self,
      Label,
      RuleSet,
      Which,
   },
   past::{
      self,
      Cell,
   },
};

const BLOCKED: u64 = 2;
const BLOCKED_RED: u32 = 0xFFED_4245;
const IGNORED_GREY: u32 = 0xFFB5_BAC1;
const MOST_MARKS: usize = 5_000;

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "ignored",
      title = "Also mark ignored people",
      about = "Show ignored next to people you ignored in Discord",
      usual = false
   )]
   ignored: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Ready,
   Added,
   Changed,
   Removed,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Relation {
   blocked: bool,
   ignored: bool,
}

struct Shelf {
   rules: RuleSet,
   shown: Vec<(u64, String)>,
}

#[derive(Default)]
struct State {
   people:       BTreeMap<u64, Relation>,
   show_ignored: bool,
   shelves:      Vec<Shelf>,
   hooks:        Vec<Listener>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn cell_id(cell: Option<&Cell>) -> Option<u64> {
   match cell? {
      Cell::Text(text) => text.trim().parse().ok(),
      Cell::Whole(number) => u64::try_from(*number).ok(),
      Cell::Bytes(bytes) => std::str::from_utf8(bytes).ok()?.trim().parse().ok(),
      _ => None,
   }
}

fn cell_true(cell: Option<&Cell>) -> bool {
   match cell {
      Some(Cell::Whole(number)) => *number != 0,
      Some(Cell::Text(text)) => matches!(text.trim(), "1" | "true"),
      Some(Cell::Bytes(bytes)) => matches!(bytes.as_slice(), b"1" | b"true"),
      _ => false,
   }
}

fn id_of(value: &Tree) -> Option<u64> {
   value
      .as_text()
      .and_then(|text| text.trim().parse().ok())
      .or_else(|| value.as_id())
}

async fn relationships() -> BTreeMap<u64, Relation> {
   let query = "SELECT k, json_extract(CAST(v AS TEXT), '$.user_id'), \
                json_extract(CAST(v AS TEXT), '$.type'), json_extract(CAST(v AS TEXT), \
                '$.user_ignored') FROM relationships";
   match past::ask(query.to_owned(), Vec::new()).await {
      Ok(rows) => {
         rows
            .rows
            .iter()
            .filter_map(|row| {
               let user = cell_id(row.get(1)).or_else(|| cell_id(row.first()))?;
               let relation = Relation {
                  blocked: cell_id(row.get(2)) == Some(BLOCKED),
                  ignored: cell_true(row.get(3)),
               };
               (relation.blocked || relation.ignored).then_some((user, relation))
            })
            .collect()
      },
      Err(err) => {
         app::warn(&format!("reading blocked people: {err}"));
         BTreeMap::new()
      },
   }
}

fn publish() {
   STATE.with_borrow_mut(|state| {
      let wanted = state
         .people
         .iter()
         .filter_map(|(user, relation)| {
            if relation.blocked {
               Some((*user, "blocked".to_owned()))
            } else if relation.ignored && state.show_ignored {
               Some((*user, "ignored".to_owned()))
            } else {
               None
            }
         })
         .take(MOST_MARKS)
         .collect::<Vec<_>>();
      for shelf in &mut state.shelves {
         if wanted == shelf.shown {
            continue;
         }
         let marks = wanted
            .iter()
            .map(|(user, text)| {
               let color = if text == "blocked" {
                  BLOCKED_RED
               } else {
                  IGNORED_GREY
               };
               Label {
                  about: *user,
                  text:  text.clone(),
                  color: Some(color),
               }
            })
            .collect::<Vec<_>>();
         match shelf.rules.label(&marks) {
            Ok(()) => shelf.shown.clone_from(&wanted),
            Err(err) => app::warn(&format!("marking blocked people: {}", err.name())),
         }
      }
   });
}

async fn reload() {
   let people = relationships().await;
   STATE.with_borrow_mut(|state| state.people = people);
   publish();
}

fn relation(payload: &Heard, removed: bool) {
   let json = payload;
   let Some(user) = json.at("id").as_ref().and_then(id_of) else {
      return;
   };
   let kind = json.id("type");
   let ignored = json.truth("user_ignored");
   STATE.with_borrow_mut(|state| {
      if removed {
         state.people.remove(&user);
         return;
      }
      let before = state.people.get(&user).copied().unwrap_or(Relation {
         blocked: false,
         ignored: false,
      });
      let now = Relation {
         blocked: kind.map_or(before.blocked, |kind| kind == BLOCKED),
         ignored: ignored.unwrap_or(before.ignored),
      };
      if now.blocked || now.ignored {
         state.people.insert(user, now);
      } else {
         state.people.remove(&user);
      }
   });
   publish();
}

struct BlockedMarks;

#[velacord_sdk::plugin(
   platform: "desktop",
   options: Options,
   tags: Hook,
   description: "Shows blocked in red next to people you blocked, in member lists and your DM list",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for BlockedMarks {
   async fn start() -> Result<(), String> {
      let shelves = [Which::Members, Which::Chats]
         .into_iter()
         .filter(|list| lists::powers(*list).mark)
         .filter_map(|list| {
            lists::rules(list)
               .inspect_err(|err| app::note(&format!("no list marks: {}", err.name())))
               .ok()
               .map(|rules| {
                  Shelf {
                     rules,
                     shown: Vec::new(),
                  }
               })
         })
         .collect::<Vec<_>>();
      if shelves.is_empty() {
         app::note("this Discord build cannot label the member or DM list");
         return Ok(());
      }
      let all = Only::ALL;
      let hooks = [
         (Hook::Ready, Event::Ready),
         (Hook::Added, Event::RelationshipAdd),
         (Hook::Changed, Event::RelationshipUpdate),
         (Hook::Removed, Event::RelationshipRemove),
      ]
      .into_iter()
      .filter_map(|(hook, event)| {
         events::listen(hook, event, all)
            .inspect_err(|err| app::warn(&format!("no {} events: {err:?}", event.name())))
            .ok()
      })
      .collect();
      let show_ignored = Options::load().ignored;
      STATE.with_borrow_mut(|state| {
         state.shelves = shelves;
         state.hooks = hooks;
         state.show_ignored = show_ignored;
      });
      reload().await;
      Ok(())
   }

   async fn changed(_key: OptionsKey, options: Options) {
      STATE.with_borrow_mut(|state| state.show_ignored = options.ignored);
      publish();
   }

   async fn heard(tag: Hook, payload: &Heard) {
      match tag {
         Hook::Ready => reload().await,
         Hook::Added | Hook::Changed => relation(payload, false),
         Hook::Removed => relation(payload, true),
      }
   }
}
