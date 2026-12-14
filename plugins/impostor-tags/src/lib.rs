mod fold;

use std::{
   cell::RefCell,
   collections::{
      HashMap,
      HashSet,
   },
};

use fold::{
   fold,
   usable,
};
use velacord::plugin::{
   discord::{
      Interceptor,
      Method,
      Request,
      Route,
      observe,
   },
   entities::Body,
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
      sleep,
   },
   json::{
      Kind,
      Value,
   },
   log::{
      Level,
      write,
   },
   stores::{
      Cell,
      Rows,
      sql,
   },
   ui::{
      Decorator,
      Piece,
      Rendered,
      decorate,
   },
};
use velacord_sdk::{
   Api,
   Decoration,
   Event,
};

const FRIEND: u64 = 1;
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
   decorator: Option<Decorator>,
   hooks:     Vec<Subscription>,
   observer:  Option<Interceptor>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn snowflake(value: &Value) -> Option<u64> {
   match value.kind() {
      Kind::Text => value.text()?.trim().parse().ok(),
      _ => value.unsigned(),
   }
   .filter(|id| *id != 0)
}

fn cell_text(rows: &Rows, row: usize, column: usize) -> Option<String> {
   match rows.rows.get(row)?.get(column)? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Integer(number) => Some(number.to_string()),
      Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Real(_) | Cell::Null => None,
   }
}

fn key_id(key: &str) -> Option<u64> {
   key.rsplit(':').next()?.trim().parse().ok().filter(|id| *id != 0)
}

fn invalidate(user: Option<u64>) {
   STATE.with_borrow(|state| {
      if let Some(decorator) = &state.decorator {
         decorator.invalidate(user);
      }
   });
}

async fn load_friends() {
   let rows = match sql(
      "SELECT json_extract(CAST(v AS TEXT), '$.user_id'), k FROM relationships \
       WHERE json_extract(CAST(v AS TEXT), '$.type') = CAST(? AS INTEGER)"
         .to_owned(),
      vec![FRIEND.to_string()],
   )
   .await
   {
      Ok(rows) => rows,
      Err(err) => {
         write(Level::Warn, &format!("could not read friends: {err}"));
         return;
      },
   };
   let friends = (0..rows.rows.len())
      .filter_map(|row| {
         cell_text(&rows, row, 0)
            .and_then(|id| id.parse().ok())
            .or_else(|| cell_text(&rows, row, 1).and_then(|key| key_id(&key)))
      })
      .collect::<HashSet<u64>>();
   let mut names = HashMap::new();
   for chunk in friends.iter().copied().collect::<Vec<_>>().chunks(200) {
      let marks = vec!["?"; chunk.len()].join(",");
      let users = sql(
         format!(
            "SELECT k, json_extract(CAST(v AS TEXT), '$.username'), \
             json_extract(CAST(v AS TEXT), '$.global_name') FROM users WHERE k IN ({marks})"
         ),
         chunk.iter().map(|id| format!("{id:020}")).collect(),
      )
      .await;
      let Ok(users) = users else {
         continue;
      };
      for row in 0..users.rows.len() {
         let Some(id) = cell_text(&users, row, 0).and_then(|key| key_id(&key)) else {
            continue;
         };
         for column in [1, 2] {
            if let Some(name) = cell_text(&users, row, column) {
               let folded = fold(&name);
               if usable(&folded) {
                  names.insert(folded, id);
               }
            }
         }
      }
   }
   STATE.with_borrow_mut(|state| {
      state.friends = friends;
      state.names = names;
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
         usable(&folded) && state.names.get(&folded).is_some_and(|friend| *friend != user)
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

fn learn_message(message: &Value) {
   let Some(author) = message.get("author") else {
      return;
   };
   let Some(id) = author.get("id").as_ref().and_then(snowflake) else {
      return;
   };
   let mut names = ["username", "global_name"]
      .iter()
      .filter_map(|key| author.get(key)?.text())
      .collect::<Vec<_>>();
   if let Some(nick) = message.get("member").and_then(|member| member.get("nick")?.text()) {
      names.push(nick);
   }
   judge(id, &names);
}

async fn load_user(user: u64) {
   let rows = sql(
      "SELECT json_extract(CAST(v AS TEXT), '$.username'), \
       json_extract(CAST(v AS TEXT), '$.global_name') FROM users WHERE k = ? LIMIT 1"
         .to_owned(),
      vec![format!("{user:020}")],
   )
   .await;
   let names = rows
      .map(|rows| (0..2).filter_map(|column| cell_text(&rows, 0, column)).collect::<Vec<_>>())
      .unwrap_or_default();
   judge(user, &names);
}

fn stale(state: &State) -> bool {
   state.asked == 0 || now().saturating_sub(state.asked) > LOAD_RETRY_MS
}

fn ask_load(state: &mut State) {
   if stale(state) {
      state.asked = now().max(1);
      defer(Hook::Load.into(), 0);
   }
}

async fn drain() {
   loop {
      let batch = STATE.with_borrow_mut(|state| {
         let batch = std::mem::take(&mut state.pending);
         state.asked = if batch.is_empty() { 0 } else { now().max(1) };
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
   grants: [gateway, discord_read],
   description: "Puts a LOOKALIKE tag next to people in chat whose name copies one of your friends but who are a different account",
   version: "1.0.1",
   author: "Velacord",
)]
impl Plugin for ImpostorTags {
   async fn init() -> Result<(), String> {
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = Vec::new();
      for (hook, event) in [
         (Hook::Messages, Event::MessageCreate),
         (Hook::RelationshipAdd, Event::RelationshipAdd),
         (Hook::RelationshipUpdate, Event::RelationshipUpdate),
         (Hook::RelationshipRemove, Event::RelationshipRemove),
      ] {
         match subscribe(hook.into(), event.name(), all) {
            Ok(subscription) => hooks.push(subscription),
            Err(err) => write(Level::Info, &format!("{} is not tracked: {}", event.name(), err.name())),
         }
      }
      let observer = observe(Hook::MessagesGet.into(), &Route {
         method:   Some(Method::Get),
         endpoint: Api::Messages.into(),
      });
      let decorator = match decorate(Hook::Author.into(), Decoration::AuthorName.name(), 0) {
         Ok(decorator) => Some(decorator),
         Err(err) => {
            write(Level::Info, &format!("no tags next to names: {}", err.name()));
            None
         },
      };
      STATE.with_borrow_mut(|state| {
         state.me = current_user();
         state.hooks = hooks;
         state.observer = Some(observer);
         state.decorator = decorator;
      });
      defer(Hook::Friends.into(), 0);
      Ok(())
   }

   fn render(tag: Hook, id: u64) -> Option<Rendered> {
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
      shown.then(|| Rendered {
         pieces: vec![Piece {
            text:  TAG_TEXT.to_owned(),
            color: Some(TAG_COLOR),
            icons: Vec::new(),
         }],
         tint:   None,
      })
   }

   async fn deferred(tag: Hook, _id: u64) {
      match tag {
         Hook::Friends => {
            load_friends().await;
            loop {
               sleep(SWEEP_MS).await;
               if STATE.with_borrow(|state| !state.pending.is_empty() && stale(state)) {
                  drain().await;
               }
            }
         },
         Hook::Load => drain().await,
         _ => {},
      }
   }

   async fn gateway_event(tag: Hook, payload: &Payload) {
      match tag {
         Hook::Messages => learn_message(&payload.json()),
         Hook::RelationshipAdd | Hook::RelationshipUpdate | Hook::RelationshipRemove => {
            load_friends().await;
         },
         _ => {},
      }
   }

   async fn discord_response(_tag: Hook, _request: Request, status: u16, body: &Body) {
      if !(200..300).contains(&status) {
         return;
      }
      let Some(list) = body.json().or_else(|| body.text().and_then(|text| Value::parse(&text))) else {
         return;
      };
      for message in list.items() {
         learn_message(&message);
      }
   }
}
