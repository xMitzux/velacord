mod cache;

use std::{
   cell::{
      Cell as Counter,
      RefCell,
   },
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
};

use crate::cache::{
   cell_text,
   rows,
};

const SETTLE_MS: u32 = 3_000;
const MOST_MARKS: usize = 5_000;
const GREY: u32 = 0xFF94_9BA4;
const ADMINISTRATOR: u64 = 1 << 3;
const VIEW_CHANNEL: u64 = 1 << 10;
const SEND_MESSAGES: u64 = 1 << 11;
const ALL: u64 = u64::MAX;
const RELOAD: u32 = 99;

const EVENTS: [&str; 8] = [
   "READY",
   "GUILD_CREATE",
   "CHANNEL_CREATE",
   "CHANNEL_UPDATE",
   "CHANNEL_DELETE",
   "GUILD_MEMBER_UPDATE",
   "GUILD_ROLE_UPDATE",
   "GUILD_ROLE_DELETE",
];

#[derive(Default)]
struct State {
   rules: Option<Rules>,
   shown: Vec<u64>,
   hooks: Vec<Subscription>,
}

struct Server {
   owner: Option<u64>,
   roles: HashMap<u64, u64>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
   static PENDING: Counter<u64> = const { Counter::new(0) };
}

fn number(value: Option<Value>) -> Option<u64> {
   let value = value?;
   value.text().and_then(|text| text.trim().parse().ok()).or_else(|| value.unsigned())
}

fn key_id(text: &str, part: usize) -> Option<u64> {
   text.split(':').nth(part)?.parse().ok()
}

async fn servers() -> HashMap<u64, Server> {
   let found = rows(
      "SELECT k, json_extract(CAST(v AS TEXT), '$.properties.owner_id'), json_extract(CAST(v AS TEXT), '$.roles') FROM guilds",
      Vec::new(),
   )
   .await;
   found
      .iter()
      .filter_map(|row| {
         let guild = cell_text(row.first())?.parse().ok()?;
         let owner = cell_text(row.get(1)).and_then(|owner| owner.parse().ok());
         let roles = cell_text(row.get(2))
            .and_then(|text| Value::parse(&text))
            .map(|list| list.items())
            .unwrap_or_default()
            .into_iter()
            .filter_map(|role| Some((number(role.get("id"))?, number(role.get("permissions")).unwrap_or(0))))
            .collect();
         Some((guild, Server { owner, roles }))
      })
      .collect()
}

async fn my_roles(me: u64) -> HashMap<u64, HashSet<u64>> {
   rows(
      "SELECT k, json_extract(CAST(v AS TEXT), '$.roles') FROM members WHERE k LIKE ?",
      vec![format!("%:{me:020}")],
   )
   .await
   .iter()
   .filter_map(|row| {
      let guild = key_id(&cell_text(row.first())?, 0)?;
      let roles = cell_text(row.get(1))
         .and_then(|text| Value::parse(&text))
         .map(|list| list.items().into_iter().filter_map(|role| number(Some(role))).collect())
         .unwrap_or_default();
      Some((guild, roles))
   })
   .collect()
}

fn base(guild: u64, server: &Server, me: u64, mine: &HashSet<u64>) -> u64 {
   if server.owner == Some(me) {
      return ALL;
   }
   let mut bits = server.roles.get(&guild).copied().unwrap_or(0);
   for role in mine {
      bits |= server.roles.get(role).copied().unwrap_or(0);
   }
   if bits & ADMINISTRATOR != 0 { ALL } else { bits }
}

fn in_channel(mut bits: u64, guild: u64, me: u64, mine: &HashSet<u64>, overwrites: &[Value]) -> u64 {
   if bits == ALL {
      return ALL;
   }
   let parts: Vec<(u64, i64, u64, u64)> = overwrites
      .iter()
      .filter_map(|overwrite| {
         Some((
            number(overwrite.get("id"))?,
            overwrite.get("type").and_then(|kind| kind.integer()).unwrap_or(0),
            number(overwrite.get("allow")).unwrap_or(0),
            number(overwrite.get("deny")).unwrap_or(0),
         ))
      })
      .collect();
   if let Some((_, _, allow, deny)) = parts.iter().find(|(id, kind, _, _)| *id == guild && *kind == 0) {
      bits = (bits & !deny) | allow;
   }
   let (mut allow, mut deny) = (0, 0);
   for (id, kind, role_allow, role_deny) in &parts {
      if *kind == 0 && *id != guild && mine.contains(id) {
         allow |= role_allow;
         deny |= role_deny;
      }
   }
   bits = (bits & !deny) | allow;
   if let Some((_, _, allow, deny)) = parts.iter().find(|(id, kind, _, _)| *id == me && *kind == 1) {
      bits = (bits & !deny) | allow;
   }
   bits
}

async fn read_only_channels() -> Option<Vec<u64>> {
   let me = current_user()?;
   let servers = servers().await;
   let roles = my_roles(me).await;
   let channels = rows(
      "SELECT k, json_extract(CAST(v AS TEXT), '$.permission_overwrites') FROM channels \
       WHERE json_extract(CAST(v AS TEXT), '$.type') IN (0, 5)",
      Vec::new(),
   )
   .await;
   let empty = HashSet::new();
   let mut found = Vec::new();
   for row in &channels {
      let Some(key) = cell_text(row.first()) else {
         continue;
      };
      let (Some(guild), Some(channel)) = (key_id(&key, 0), key_id(&key, 1)) else {
         continue;
      };
      let Some(server) = servers.get(&guild) else {
         continue;
      };
      let Some(mine) = roles.get(&guild).or_else(|| (server.owner == Some(me)).then_some(&empty)) else {
         continue;
      };
      let overwrites = cell_text(row.get(1))
         .and_then(|text| Value::parse(&text))
         .map(|list| list.items())
         .unwrap_or_default();
      let bits = in_channel(base(guild, server, me, mine), guild, me, mine, &overwrites);
      if bits & VIEW_CHANNEL != 0 && bits & SEND_MESSAGES == 0 {
         found.push(channel);
      }
   }
   found.sort_unstable();
   found.truncate(MOST_MARKS);
   Some(found)
}

async fn reload() {
   let Some(channels) = read_only_channels().await else {
      return;
   };
   STATE.with_borrow_mut(|state| {
      let Some(rules) = state.rules.as_ref() else {
         return;
      };
      if channels == state.shown {
         return;
      }
      let marks: Vec<Marked> = channels
         .iter()
         .map(|channel| {
            Marked {
               id:   *channel,
               mark: Mark {
                  text:  "read only".to_owned(),
                  color: Some(GREY),
               },
            }
         })
         .collect();
      match rules.mark(&marks) {
         Ok(()) => state.shown = channels,
         Err(err) => write(Level::Warn, &format!("readonly-marks: {}", err.name())),
      }
   });
}

fn reload_soon() {
   let id = PENDING.get() + 1;
   PENDING.set(id);
   defer(RELOAD, id);
}

struct ReadonlyMarks;

#[velacord_sdk::plugin(
   platform: "desktop",
   grants: [gateway],
   description: "Marks channels in the channel list where you can read but not write, so you know before you start typing",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for ReadonlyMarks {
   async fn init() -> Result<(), String> {
      if !abilities(SideList::Channels).mark {
         write(Level::Info, "readonly-marks: this Discord build cannot label the channel list");
         return Ok(());
      }
      let rules = rules_for(SideList::Channels).map_err(|err| err.name().to_owned())?;
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let hooks = EVENTS
         .iter()
         .filter_map(|event| subscribe(0, event, all).ok())
         .collect();
      STATE.with_borrow_mut(|state| {
         state.rules = Some(rules);
         state.hooks = hooks;
         state.shown.clear();
      });
      reload().await;
      Ok(())
   }

   async fn deferred(tag: u32, id: u64) {
      if tag != RELOAD {
         return;
      }
      sleep(SETTLE_MS).await;
      if PENDING.get() == id {
         reload().await;
      }
   }

   async fn gateway_event(_tag: u32, payload: &Payload) {
      if payload.event() == "GUILD_MEMBER_UPDATE" {
         let user = number(payload.json().get("user").and_then(|user| user.get("id")));
         if user.is_none() || user != current_user() {
            return;
         }
      }
      reload_soon();
   }
}
