use std::{
   cell::RefCell,
   collections::{
      HashMap,
      HashSet,
   },
};

use velacord::plugin::{
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::{
      current_user,
      defer,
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
   ui::notify,
};
use velacord_sdk::Event;

const GROUP_DM: u64 = 3;
const RECIPIENT_ADD: u64 = 1;
const FRIEND: u64 = 1;
const WAIT_FOR_ADDER_MS: u32 = 3_000;
const KNOWN_LIMIT: usize = 5_000;
const NAMES_SHOWN: usize = 3;

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "whenAllFriends",
      title = "Also when everyone is a friend",
      description = "Notify even if every other member of the group is your friend",
      default = true
   )]
   when_all_friends: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Load,
   ChannelCreate,
   Messages,
   Announce,
}

struct Pending {
   name:    Option<String>,
   owner:   Option<u64>,
   members: Vec<(u64, Option<String>)>,
   adder:   Option<(u64, Option<String>)>,
}

#[derive(Default)]
struct State {
   me:      Option<u64>,
   known:   HashSet<u64>,
   pending: HashMap<u64, Pending>,
   hooks:   Vec<Subscription>,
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

fn shown_name(user: &Value) -> Option<String> {
   ["global_name", "username"]
      .iter()
      .filter_map(|key| user.get(key)?.text())
      .find(|name| !name.trim().is_empty())
}

async fn learn_known() {
   let rows = sql(
      "SELECT k FROM channels WHERE json_extract(CAST(v AS TEXT), '$.type') = CAST(? AS INTEGER)".to_owned(),
      vec![GROUP_DM.to_string()],
   )
   .await;
   match rows {
      Ok(rows) => {
         let ids = (0..rows.rows.len())
            .filter_map(|row| cell_text(&rows, row, 0).and_then(|key| key_id(&key)))
            .collect::<Vec<_>>();
         STATE.with_borrow_mut(|state| state.known.extend(ids));
      },
      Err(err) => write(Level::Warn, &format!("could not read groups: {err}")),
   }
}

async fn friends() -> HashSet<u64> {
   let rows = sql(
      "SELECT json_extract(CAST(v AS TEXT), '$.user_id'), k FROM relationships \
       WHERE json_extract(CAST(v AS TEXT), '$.type') = CAST(? AS INTEGER)"
         .to_owned(),
      vec![FRIEND.to_string()],
   )
   .await;
   let rows = match rows {
      Ok(rows) => rows,
      Err(err) => {
         write(Level::Warn, &format!("could not read friends: {err}"));
         return HashSet::new();
      },
   };
   (0..rows.rows.len())
      .filter_map(|row| {
         cell_text(&rows, row, 0)
            .and_then(|id| id.parse().ok())
            .or_else(|| cell_text(&rows, row, 1).and_then(|key| key_id(&key)))
      })
      .collect()
}

async fn cached_name(user: u64) -> Option<String> {
   let rows = sql(
      "SELECT json_extract(CAST(v AS TEXT), '$.global_name'), \
       json_extract(CAST(v AS TEXT), '$.username') FROM users WHERE k = ? LIMIT 1"
         .to_owned(),
      vec![format!("{user:020}")],
   )
   .await
   .ok()?;
   (0..2)
      .filter_map(|column| cell_text(&rows, 0, column))
      .find(|name| !name.trim().is_empty())
}

async fn name_of(user: u64, known: Option<String>) -> String {
   match known {
      Some(name) => name,
      None => cached_name(user).await.unwrap_or_else(|| "Someone".to_owned()),
   }
}

fn members_of(channel: &Value, me: Option<u64>) -> Vec<(u64, Option<String>)> {
   let mut members = Vec::new();
   if let Some(recipients) = channel.get("recipients") {
      for recipient in recipients.items() {
         if let Some(id) = snowflake(&recipient) {
            members.push((id, None));
         } else if let Some(id) = recipient.get("id").as_ref().and_then(snowflake) {
            members.push((id, shown_name(&recipient)));
         }
      }
   }
   if let Some(ids) = channel.get("recipient_ids") {
      for id in ids.items().iter().filter_map(snowflake) {
         if !members.iter().any(|(known, _)| *known == id) {
            members.push((id, None));
         }
      }
   }
   members.retain(|(id, _)| Some(*id) != me);
   members
}

async fn announce(channel: u64) {
   sleep(WAIT_FOR_ADDER_MS).await;
   let Some(pending) = STATE.with_borrow_mut(|state| state.pending.remove(&channel)) else {
      return;
   };
   let friends = friends().await;
   let strangers = pending
      .members
      .iter()
      .filter(|(id, _)| !friends.contains(id))
      .count();
   if strangers == 0 && !Options::load().when_all_friends {
      return;
   }
   let title = match pending.adder.clone() {
      Some((id, name)) => format!("{} added you to a group", name_of(id, name).await),
      None => "You were added to a group".to_owned(),
   };
   let mut names = Vec::new();
   for (id, name) in pending.members.iter().take(NAMES_SHOWN) {
      names.push(name_of(*id, name.clone()).await);
   }
   let more = pending.members.len().saturating_sub(NAMES_SHOWN);
   let mut group = match pending.name.filter(|name| !name.trim().is_empty()) {
      Some(name) => format!("\"{name}\" with "),
      None => "A group with ".to_owned(),
   };
   group.push_str(&names.join(", "));
   if more > 0 {
      group.push_str(&format!(" and {more} more"));
   }
   let owner = match (pending.adder.as_ref().map(|(id, _)| *id), pending.owner) {
      (None, Some(owner)) => format!(" It was started by {}.", name_of(owner, None).await),
      _ => String::new(),
   };
   let verdict = match strangers {
      0 => "Everyone in it is your friend.".to_owned(),
      1 => "1 person in it is not your friend. Be careful with links and files from people you don't know.".to_owned(),
      many => format!(
         "{many} people in it are not your friends. Be careful with links and files from people you don't know."
      ),
   };
   notify(&title, Some(&format!("{group}.{owner} {verdict}")), false);
}

struct GroupAddAlert;

#[velacord_sdk::plugin(
   tags: Hook,
   settings: Options,
   grants: [gateway],
   description: "Notifies you when someone adds you to a group chat, with who did it and how many strangers are in it",
   version: "1.0.1",
   author: "Velacord",
)]
impl Plugin for GroupAddAlert {
   async fn init() -> Result<(), String> {
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = Vec::new();
      for (hook, event) in [(Hook::ChannelCreate, Event::ChannelCreate), (Hook::Messages, Event::MessageCreate)] {
         match subscribe(hook.into(), event.name(), all) {
            Ok(subscription) => hooks.push(subscription),
            Err(err) => write(Level::Info, &format!("{} is not tracked: {}", event.name(), err.name())),
         }
      }
      STATE.with_borrow_mut(|state| {
         state.me = current_user();
         state.hooks = hooks;
      });
      defer(Hook::Load.into(), 0);
      Ok(())
   }

   async fn deferred(tag: Hook, id: u64) {
      match tag {
         Hook::Load => learn_known().await,
         Hook::Announce => announce(id).await,
         _ => {},
      }
   }

   async fn gateway_event(tag: Hook, payload: &Payload) {
      let json = payload.json();
      match tag {
         Hook::ChannelCreate => {
            if json.get("type").and_then(|kind| kind.unsigned()) != Some(GROUP_DM) {
               return;
            }
            let Some(channel) = json.get("id").as_ref().and_then(snowflake) else {
               return;
            };
            let owner = json.get("owner_id").as_ref().and_then(snowflake);
            let me = STATE.with_borrow(|state| state.me);
            let fresh = STATE.with_borrow_mut(|state| {
               if state.known.len() >= KNOWN_LIMIT {
                  state.known.clear();
               }
               state.known.insert(channel)
            });
            if !fresh || (owner.is_some() && owner == me) {
               return;
            }
            let pending = Pending {
               name: json.get("name").and_then(|name| name.text()),
               owner,
               members: members_of(&json, me),
               adder: None,
            };
            STATE.with_borrow_mut(|state| state.pending.insert(channel, pending));
            defer(Hook::Announce.into(), channel);
         },
         Hook::Messages => {
            if json.get("type").and_then(|kind| kind.unsigned()) != Some(RECIPIENT_ADD) {
               return;
            }
            let Some(channel) = payload.channel().or_else(|| json.get("channel_id").as_ref().and_then(snowflake)) else {
               return;
            };
            let Some(author) = json.get("author") else {
               return;
            };
            let Some(adder) = author.get("id").as_ref().and_then(snowflake) else {
               return;
            };
            let name = shown_name(&author);
            STATE.with_borrow_mut(|state| {
               let me = state.me;
               if Some(adder) == me {
                  state.pending.remove(&channel);
                  return;
               }
               if let Some(pending) = state.pending.get_mut(&channel) {
                  let mentions_me = json.get("mentions").is_none_or(|mentions| {
                     mentions.items().iter().any(|user| {
                        user.get("id").as_ref().and_then(snowflake).or_else(|| snowflake(user)) == me
                     })
                  });
                  if mentions_me {
                     pending.adder = Some((adder, name));
                  }
               }
            });
         },
         _ => {},
      }
   }
}
