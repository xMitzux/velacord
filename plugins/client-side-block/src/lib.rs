use std::{
   cell::RefCell,
   collections::BTreeSet,
};

use exports::velacord::plugin::rewrite_handler::Verdict;
use velacord::plugin::{
   discord::{
      Interceptor,
      Method,
      Request,
      Response,
      Route,
      get,
   },
   discord_write::intercept_responses,
   entities::Body,
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::{
      current_user,
      now,
   },
   json::{
      Kind,
      Value,
   },
   log::{
      Level,
      write,
   },
   rewrite::{
      enqueue,
      intercept,
      set_raw_json,
   },
   storage,
   stores::{
      Cell,
      sql,
   },
   types::Icon,
   ui::{
      Action,
      Choice,
      MenuAction,
      MenuTarget,
      add_menu_action,
      toast,
   },
};
use velacord_sdk::{
   Api,
   Event,
};

const HIDDEN_KEY: &str = "hidden";
const BLOCKED: u64 = 2;
const TOP_UP_PAGES: usize = 3;
const TOP_UP_BUDGET_MS: u64 = 2500;
const PAGE: usize = 100;

#[derive(Clone, Copy, Default, PartialEq, Eq, velacord_sdk::Choice)]
enum ReplyLook {
   #[default]
   #[choice(value = "note", label = "Show a short note")]
   Note,
   #[choice(value = "keep", label = "Leave the reply line as it is")]
   Keep,
}

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "usersToBlock",
      title = "Hidden people",
      description = "You can also right-click someone and pick Hide messages",
      default = "",
      ids = "users"
   )]
   users:          String,
   #[setting(
      key = "hideBlockedUsers",
      title = "Also hide blocked people",
      description = "Hide people you blocked in Discord the same way",
      default = true
   )]
   hide_blocked:   bool,
   #[setting(
      key = "hideTyping",
      title = "Hide their typing",
      description = "Don't show when hidden people are typing",
      default = true
   )]
   hide_typing:    bool,
   #[setting(
      key = "blockedReplyDisplay",
      title = "Replies to hidden people",
      description = "What the reply line above a message shows when it answers someone hidden",
      default = ReplyLook::Note
   )]
   reply_look:     ReplyLook,
   #[setting(
      key = "guildBlackList",
      title = "Servers to leave alone",
      description = "Nobody is hidden in these servers",
      default = "",
      ids = "servers"
   )]
   skip_guilds:    String,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Created,
   Updated,
   Typing,
   RelationshipAdd,
   RelationshipUpdate,
   RelationshipRemove,
   MessagesGet,
   Menu,
}

#[derive(Default)]
struct State {
   picked:       BTreeSet<u64>,
   blocked:      BTreeSet<u64>,
   hooks:        Vec<Subscription>,
   interceptors: Vec<Interceptor>,
   menu:         Option<Action>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn ids_in(text: &str) -> BTreeSet<u64> {
   text
      .split(|letter: char| letter == ',' || letter.is_whitespace())
      .filter_map(|part| part.trim().parse::<u64>().ok())
      .collect()
}

fn load_picked() -> BTreeSet<u64> {
   storage::get(HIDDEN_KEY)
      .and_then(|text| Value::parse(&text))
      .map(|list| list.items().iter().filter_map(Value::unsigned).collect())
      .unwrap_or_default()
}

fn save_picked(picked: &BTreeSet<u64>) {
   let list = picked.iter().map(|id| format!("\"{id}\"")).collect::<Vec<_>>().join(",");
   if let Err(err) = storage::set(HIDDEN_KEY, &format!("[{list}]")) {
      write(Level::Warn, &format!("saving hidden people: {err:?}"));
   }
}

fn hidden_people() -> BTreeSet<u64> {
   let options = Options::load();
   let mut all = ids_in(&options.users);
   STATE.with_borrow(|state| {
      all.extend(state.picked.iter().copied());
      if options.hide_blocked {
         all.extend(state.blocked.iter().copied());
      }
   });
   all
}

fn hides(user: Option<u64>, guild: Option<u64>) -> bool {
   let Some(user) = user else {
      return false;
   };
   if Some(user) == current_user() {
      return false;
   }
   if guild.is_some_and(|guild| ids_in(&Options::load().skip_guilds).contains(&guild)) {
      return false;
   }
   hidden_people().contains(&user)
}

fn author_of(message: &Value) -> Option<u64> {
   message.get("author")?.get("id")?.unsigned()
}

fn guild_of(message: &Value) -> Option<u64> {
   message.get("guild_id").and_then(|id| id.unsigned())
}

fn soften_reply(message: &Value) -> bool {
   if Options::load().reply_look != ReplyLook::Note {
      return false;
   }
   let Some(referenced) = message.get("referenced_message") else {
      return false;
   };
   if referenced.kind() != Kind::Object || !hides(author_of(&referenced), guild_of(message)) {
      return false;
   }
   referenced.set("content", "\"Replying to a hidden message\"");
   referenced.set("attachments", "[]");
   referenced.set("embeds", "[]");
   message.set("referenced_message", &referenced.to_text())
}

fn relationship_user(value: &Value) -> Option<u64> {
   value
      .get("id")
      .and_then(|id| id.unsigned())
      .or_else(|| value.get("user")?.get("id")?.unsigned())
}

fn text_of(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
      _ => None,
   }
}

async fn load_blocked() {
   let rows = match sql("SELECT CAST(v AS TEXT) FROM relationships".to_owned(), Vec::new()).await {
      Ok(rows) => rows,
      Err(err) => {
         write(Level::Warn, &format!("reading blocked people: {err}"));
         return;
      },
   };
   let blocked = rows
      .rows
      .iter()
      .filter_map(|row| Value::parse(&text_of(row.first())?))
      .filter(|value| value.get("type").and_then(|kind| kind.unsigned()) == Some(BLOCKED))
      .filter_map(|value| relationship_user(&value))
      .collect::<BTreeSet<_>>();
   STATE.with_borrow_mut(|state| state.blocked = blocked);
}

async fn purge(users: Vec<u64>) {
   if users.is_empty() {
      return;
   }
   let marks = vec!["?"; users.len()].join(",");
   let query = format!(
      "SELECT k FROM messages WHERE CAST(json_extract(CAST(v AS TEXT), '$.author.id') AS TEXT) IN ({marks})"
   );
   let rows = match sql(query, users.iter().map(u64::to_string).collect()).await {
      Ok(rows) => rows,
      Err(err) => {
         write(Level::Warn, &format!("removing hidden messages: {err}"));
         return;
      },
   };
   for row in rows.rows {
      let Some(key) = text_of(row.first()) else {
         continue;
      };
      let Some((channel, message)) = key.split_once(':') else {
         continue;
      };
      let (Ok(channel), Ok(message)) = (channel.parse::<u64>(), message.parse::<u64>()) else {
         continue;
      };
      let delete = format!(r#"{{"id":"{message}","channel_id":"{channel}"}}"#);
      if enqueue(Event::MessageDelete.name(), &delete).is_err() {
         return;
      }
   }
}

fn visible(page: &[Value]) -> Vec<Value> {
   page
      .iter()
      .filter(|message| !hides(author_of(message), guild_of(message)))
      .filter_map(|message| {
         soften_reply(message);
         Value::parse(&message.to_text())
      })
      .collect()
}

fn query_value(query: &[(String, String)], key: &str) -> Option<String> {
   query.iter().find(|(name, _)| name == key).map(|(_, value)| value.clone())
}

fn edge_ids(page: &[Value]) -> (Option<u64>, Option<u64>) {
   let id = |message: Option<&Value>| message?.get("id")?.unsigned();
   (id(page.first()), id(page.last()))
}

async fn top_up(channel: u64, before: bool, page: &[Value], wanted: usize) -> Option<Vec<Value>> {
   let started = now();
   let mut kept = visible(page);
   let (mut first, mut last) = edge_ids(page);
   let mut last_len = page.len();
   for _ in 0..TOP_UP_PAGES {
      if kept.len() >= wanted || last_len < PAGE.min(wanted) {
         break;
      }
      if now().saturating_sub(started) > TOP_UP_BUDGET_MS {
         return None;
      }
      let anchor = if before { last } else { first }?;
      let direction = if before { "before" } else { "after" };
      let response = get(format!("/channels/{channel}/messages?limit={PAGE}&{direction}={anchor}"))
         .await
         .ok()?;
      if !(200..300).contains(&response.status) {
         return None;
      }
      let more = Value::parse(&response.body)?;
      if more.kind() != Kind::Array {
         return None;
      }
      let items = more.items();
      (first, last) = edge_ids(&items);
      last_len = items.len();
      let more_kept = visible(&items);
      if before {
         kept.extend(more_kept);
      } else {
         let mut joined = more_kept;
         joined.extend(kept);
         kept = joined;
      }
      if last_len < PAGE {
         break;
      }
   }
   if before {
      kept.truncate(wanted);
   } else {
      let start = kept.len().saturating_sub(wanted);
      kept.drain(..start);
   }
   Some(kept)
}

fn array_text(items: &[Value]) -> String {
   format!("[{}]", items.iter().map(Value::to_text).collect::<Vec<_>>().join(","))
}

fn menu_row() -> MenuAction {
   MenuAction {
      row:         Choice {
         label:  "Hide messages".to_owned(),
         icon:   Some(Icon::Mana("EyeSlash".to_owned())),
         danger: false,
      },
      priority:    0,
      conditional: true,
      children:    vec![Choice {
         label:  "Hide this person".to_owned(),
         icon:   Some(Icon::Mana("EyeSlash".to_owned())),
         danger: true,
      }],
   }
}

struct ClientSideBlock;

#[velacord_sdk::plugin(
   grants: [rewrite, discord_write],
   settings: Options,
   tags: Hook,
   description: "Hides the messages and typing of a person on your side only, without blocking or ignoring them",
   warning: "Saves the IDs of the people you hide on this PC. Hiding also removes their messages from the copy of chats that Discord keeps on this PC. Their voice, profile, member list entry and reactions stay visible",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for ClientSideBlock {
   async fn init() -> Result<(), String> {
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = vec![
         intercept(Hook::Created.into(), Event::MessageCreate.name(), all)
            .map_err(|err| format!("no message events: {err:?}"))?,
         intercept(Hook::Updated.into(), Event::MessageUpdate.name(), all)
            .map_err(|err| format!("no message events: {err:?}"))?,
      ];
      match intercept(Hook::Typing.into(), Event::TypingStart.name(), all) {
         Ok(hook) => hooks.push(hook),
         Err(err) => write(Level::Info, &format!("typing is not filtered: {err:?}")),
      }
      for (hook, event) in [
         (Hook::RelationshipAdd, Event::RelationshipAdd),
         (Hook::RelationshipUpdate, Event::RelationshipUpdate),
         (Hook::RelationshipRemove, Event::RelationshipRemove),
      ] {
         if let Ok(subscription) = subscribe(hook.into(), event.name(), all) {
            hooks.push(subscription);
         }
      }
      let interceptors = vec![intercept_responses(Hook::MessagesGet.into(), &Route {
         method:   Some(Method::Get),
         endpoint: Api::Messages.into(),
      })];
      let menu = add_menu_action(Hook::Menu.into(), MenuTarget::User, &menu_row())
         .inspect_err(|err| write(Level::Info, &format!("no menu row on people: {}", err.name())))
         .ok();
      let picked = load_picked();
      STATE.with_borrow_mut(|state| {
         state.picked = picked;
         state.hooks = hooks;
         state.interceptors = interceptors;
         state.menu = menu;
      });
      load_blocked().await;
      purge(hidden_people().into_iter().collect()).await;
      Ok(())
   }

   fn rewrite(tag: Hook, payload: &Payload) -> Verdict {
      match tag {
         Hook::Created | Hook::Updated => {
            let json = payload.json();
            if hides(payload.author().or_else(|| author_of(&json)), payload.guild()) {
               return Verdict::Drop;
            }
            if soften_reply(&json)
               && let Err(err) = set_raw_json(payload, &json.to_text())
            {
               write(Level::Warn, &format!("a reply was not hidden: {err:?}"));
            }
            Verdict::Keep
         },
         Hook::Typing => {
            let json = payload.json();
            let user = json.get("user_id").and_then(|id| id.unsigned());
            if Options::load().hide_typing && hides(user, payload.guild()) {
               Verdict::Drop
            } else {
               Verdict::Keep
            }
         },
         _ => Verdict::Keep,
      }
   }

   async fn gateway_event(tag: Hook, payload: &Payload) {
      let json = payload.json();
      let Some(user) = relationship_user(&json) else {
         return;
      };
      let blocked = tag != Hook::RelationshipRemove
         && json.get("type").and_then(|kind| kind.unsigned()) == Some(BLOCKED);
      STATE.with_borrow_mut(|state| {
         if blocked {
            state.blocked.insert(user);
         } else {
            state.blocked.remove(&user);
         }
      });
      if blocked && Options::load().hide_blocked {
         purge(vec![user]).await;
      }
   }

   async fn discord_rewrite_response(
      _tag: Hook,
      request: Request,
      status: u16,
      body: &Body,
   ) -> Option<Response> {
      if !(200..300).contains(&status) {
         return None;
      }
      let list = Value::parse(&body.text()?)?;
      if list.kind() != Kind::Array {
         return None;
      }
      let page = list.items();
      let kept = visible(&page);
      let replies_changed = page.iter().any(|message| {
         message
            .get("referenced_message")
            .is_some_and(|referenced| hides(author_of(&referenced), guild_of(message)))
      });
      if kept.len() == page.len() && !replies_changed {
         return None;
      }
      let limit = query_value(&request.query, "limit")
         .and_then(|value| value.parse::<usize>().ok())
         .unwrap_or(50);
      let refilled = match request.channel {
         Some(channel)
            if kept.len() < page.len()
               && page.len() >= limit
               && query_value(&request.query, "around").is_none() =>
         {
            let before = query_value(&request.query, "after").is_none();
            top_up(channel, before, &page, page.len()).await
         },
         _ => None,
      };
      Some(Response {
         status,
         body: array_text(&refilled.unwrap_or(kept)),
      })
   }

   fn menu_action_visible(_tag: Hook, _target: MenuTarget, id: u64) -> bool {
      Some(id) != current_user()
   }

   fn menu_children(_tag: Hook, _target: MenuTarget, id: u64) -> Vec<Choice> {
      let hidden = STATE.with_borrow(|state| state.picked.contains(&id));
      vec![Choice {
         label:  if hidden { "Show this person again" } else { "Hide this person" }.to_owned(),
         icon:   None,
         danger: !hidden,
      }]
   }

   async fn menu_action(_tag: Hook, _child: Option<u32>, _target: MenuTarget, id: u64) {
      if ids_in(&Options::load().users).contains(&id) {
         toast("This person is in the plugin settings. Remove them there to show them again");
         return;
      }
      let hidden = STATE.with_borrow_mut(|state| {
         let hidden = if state.picked.remove(&id) {
            false
         } else {
            state.picked.insert(id);
            true
         };
         save_picked(&state.picked);
         hidden
      });
      if hidden {
         purge(vec![id]).await;
         toast("Hidden. You won't see their messages anymore");
      } else {
         toast("Shown again. Reopen a channel to see their messages");
      }
   }

   async fn setting_changed(_key: OptionsKey, _options: Options) {
      purge(hidden_people().into_iter().collect()).await;
   }
}
