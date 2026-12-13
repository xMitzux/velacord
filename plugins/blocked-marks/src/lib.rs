use std::{
   cell::RefCell,
   collections::BTreeMap,
};

use velacord::plugin::{
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   json::Value,
   lists::{
      Mark,
      Marked,
      Rules,
      SideList,
      abilities,
      rules_for,
   },
   log::{
      Level,
      write,
   },
   stores::{
      Cell,
      sql,
   },
};
use velacord_sdk::Event;

const BLOCKED: u64 = 2;
const BLOCKED_RED: u32 = 0xFFED_4245;
const IGNORED_GREY: u32 = 0xFFB5_BAC1;
const MOST_MARKS: usize = 5_000;

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "ignored",
      title = "Also mark ignored people",
      description = "Show ignored next to people you ignored in Discord",
      default = false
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
   rules: Rules,
   shown: Vec<(u64, String)>,
}

#[derive(Default)]
struct State {
   people:       BTreeMap<u64, Relation>,
   show_ignored: bool,
   shelves:      Vec<Shelf>,
   hooks:        Vec<Subscription>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn cell_id(cell: Option<&Cell>) -> Option<u64> {
   match cell? {
      Cell::Text(text) => text.trim().parse().ok(),
      Cell::Integer(number) => u64::try_from(*number).ok(),
      Cell::Blob(bytes) => std::str::from_utf8(bytes).ok()?.trim().parse().ok(),
      _ => None,
   }
}

fn cell_true(cell: Option<&Cell>) -> bool {
   match cell {
      Some(Cell::Integer(number)) => *number != 0,
      Some(Cell::Text(text)) => matches!(text.trim(), "1" | "true"),
      Some(Cell::Blob(bytes)) => matches!(bytes.as_slice(), b"1" | b"true"),
      _ => false,
   }
}

fn id_of(value: &Value) -> Option<u64> {
   value
      .text()
      .and_then(|text| text.trim().parse().ok())
      .or_else(|| value.unsigned())
}

async fn relationships() -> BTreeMap<u64, Relation> {
   let query = "SELECT k, json_extract(CAST(v AS TEXT), '$.user_id'), \
                json_extract(CAST(v AS TEXT), '$.type'), json_extract(CAST(v AS TEXT), \
                '$.user_ignored') FROM relationships";
   match sql(query.to_owned(), Vec::new()).await {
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
         write(Level::Warn, &format!("reading blocked people: {err}"));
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
               let color = if text == "blocked" { BLOCKED_RED } else { IGNORED_GREY };
               Marked {
                  id:   *user,
                  mark: Mark {
                     text:  text.clone(),
                     color: Some(color),
                  },
               }
            })
            .collect::<Vec<_>>();
         match shelf.rules.mark(&marks) {
            Ok(()) => shelf.shown.clone_from(&wanted),
            Err(err) => write(Level::Warn, &format!("marking blocked people: {}", err.name())),
         }
      }
   });
}

async fn reload() {
   let people = relationships().await;
   STATE.with_borrow_mut(|state| state.people = people);
   publish();
}

fn relation(payload: &Payload, removed: bool) {
   let json = payload.json();
   let Some(user) = json.get("id").as_ref().and_then(id_of) else {
      return;
   };
   let kind = json.get("type").and_then(|kind| kind.unsigned());
   let ignored = json.get("user_ignored").and_then(|flag| flag.boolean());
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
   grants: [gateway],
   settings: Options,
   tags: Hook,
   description: "Shows blocked in red next to people you blocked, in member lists and your DM list",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for BlockedMarks {
   async fn init() -> Result<(), String> {
      let shelves = [SideList::Members, SideList::DirectMessages]
         .into_iter()
         .filter(|list| abilities(*list).mark)
         .filter_map(|list| {
            rules_for(list)
               .inspect_err(|err| write(Level::Info, &format!("no list marks: {}", err.name())))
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
         write(Level::Info, "this Discord build cannot label the member or DM list");
         return Ok(());
      }
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let hooks = [
         (Hook::Ready, Event::Ready),
         (Hook::Added, Event::RelationshipAdd),
         (Hook::Changed, Event::RelationshipUpdate),
         (Hook::Removed, Event::RelationshipRemove),
      ]
      .into_iter()
      .filter_map(|(hook, event)| {
         subscribe(hook.into(), event.name(), all)
            .inspect_err(|err| write(Level::Warn, &format!("no {} events: {err:?}", event.name())))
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

   async fn setting_changed(_key: OptionsKey, options: Options) {
      STATE.with_borrow_mut(|state| state.show_ignored = options.ignored);
      publish();
   }

   async fn gateway_event(tag: Hook, payload: &Payload) {
      match tag {
         Hook::Ready => reload().await,
         Hook::Added | Hook::Changed => relation(payload, false),
         Hook::Removed => relation(payload, true),
      }
   }
}
