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

const FRIEND: u64 = 1;
const INCOMING_REQUEST: u64 = 3;
const REQUEST_GREY: u32 = 0xFFB5_BAC1;
const MOST_MARKS: usize = 5_000;

#[derive(Clone, Copy, Default, PartialEq, Eq, velacord_sdk::Choice)]
enum Tint {
   #[default]
   #[choice(value = "gold", label = "Gold")]
   Gold,
   #[choice(value = "pink", label = "Pink")]
   Pink,
   #[choice(value = "blue", label = "Blue")]
   Blue,
   #[choice(value = "green", label = "Green")]
   Green,
   #[choice(value = "purple", label = "Purple")]
   Purple,
}

impl Tint {
   const fn argb(self) -> u32 {
      match self {
         Self::Gold => 0xFFF1_C40F,
         Self::Pink => 0xFFEB_459E,
         Self::Blue => 0xFF58_65F2,
         Self::Green => 0xFF2E_CC71,
         Self::Purple => 0xFF9B_59B6,
      }
   }
}

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "color",
      title = "Star color",
      description = "The color of the star next to your friends",
      default = Tint::Gold
   )]
   color:    Tint,
   #[setting(
      key = "requests",
      title = "Also mark friend requests",
      description = "Show wants to be friends next to people who sent you a friend request",
      default = false
   )]
   requests: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Ready,
   Added,
   Changed,
   Removed,
}

#[derive(Default)]
struct State {
   kinds:    BTreeMap<u64, u64>,
   color:    u32,
   requests: bool,
   rules:    Option<Rules>,
   shown:    Vec<(u64, String, u32)>,
   hooks:    Vec<Subscription>,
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

fn id_of(value: &Value) -> Option<u64> {
   value
      .text()
      .and_then(|text| text.trim().parse().ok())
      .or_else(|| value.unsigned())
}

async fn relationships() -> BTreeMap<u64, u64> {
   let query = "SELECT k, json_extract(CAST(v AS TEXT), '$.user_id'), \
                json_extract(CAST(v AS TEXT), '$.type') FROM relationships";
   match sql(query.to_owned(), Vec::new()).await {
      Ok(rows) => {
         rows
            .rows
            .iter()
            .filter_map(|row| {
               let user = cell_id(row.get(1)).or_else(|| cell_id(row.first()))?;
               Some((user, cell_id(row.get(2))?))
            })
            .collect()
      },
      Err(err) => {
         write(Level::Warn, &format!("reading friends: {err}"));
         BTreeMap::new()
      },
   }
}

fn publish() {
   STATE.with_borrow_mut(|state| {
      let Some(rules) = state.rules.as_ref() else {
         return;
      };
      let wanted = state
         .kinds
         .iter()
         .filter_map(|(user, kind)| {
            match *kind {
               FRIEND => Some((*user, "★".to_owned(), state.color)),
               INCOMING_REQUEST if state.requests => {
                  Some((*user, "wants to be friends".to_owned(), REQUEST_GREY))
               },
               _ => None,
            }
         })
         .take(MOST_MARKS)
         .collect::<Vec<_>>();
      if wanted == state.shown {
         return;
      }
      let marks = wanted
         .iter()
         .map(|(user, text, color)| {
            Marked {
               id:   *user,
               mark: Mark {
                  text:  text.clone(),
                  color: Some(*color),
               },
            }
         })
         .collect::<Vec<_>>();
      match rules.mark(&marks) {
         Ok(()) => state.shown = wanted,
         Err(err) => write(Level::Warn, &format!("marking friends: {}", err.name())),
      }
   });
}

async fn reload() {
   let kinds = relationships().await;
   STATE.with_borrow_mut(|state| state.kinds = kinds);
   publish();
}

fn relation(payload: &Payload, removed: bool) {
   let json = payload.json();
   let Some(user) = json.get("id").as_ref().and_then(id_of) else {
      return;
   };
   let kind = json.get("type").and_then(|kind| kind.unsigned());
   STATE.with_borrow_mut(|state| {
      match (removed, kind) {
         (true, _) => {
            state.kinds.remove(&user);
         },
         (false, Some(kind)) => {
            state.kinds.insert(user, kind);
         },
         (false, None) => {},
      }
   });
   publish();
}

fn take_options(options: &Options) {
   STATE.with_borrow_mut(|state| {
      state.color = options.color.argb();
      state.requests = options.requests;
   });
}

struct FriendMarks;

#[velacord_sdk::plugin(
   platform: "desktop",
   grants: [gateway],
   settings: Options,
   tags: Hook,
   description: "Puts a star next to your friends in server member lists so you spot them quickly",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for FriendMarks {
   async fn init() -> Result<(), String> {
      if !abilities(SideList::Members).mark {
         write(Level::Info, "this Discord build cannot label the member list");
         return Ok(());
      }
      let list_rules = rules_for(SideList::Members).map_err(|err| err.name().to_owned())?;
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
      take_options(&Options::load());
      STATE.with_borrow_mut(|state| {
         state.rules = Some(list_rules);
         state.hooks = hooks;
         state.shown.clear();
      });
      reload().await;
      Ok(())
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      take_options(&options);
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
