use std::{
   cell::RefCell,
   collections::HashMap,
};

use velacord_sdk::{
   Tree,
   app,
   data::Kind,
   events::{
      self,
      Event,
      Heard,
      Listener,
      Only,
   },
   past::{
      self,
      Cell,
      Table,
   },
   rest::{
      self,
      Method,
      Request,
      Route,
      Target,
   },
   screen::{
      self,
      Note,
   },
};

const NUKE_WINDOW_MS: u64 = 60_000;
const NUKE_COOLDOWN_MS: u64 = 10 * 60_000;
const OWN_CHANGE_MS: u64 = 30_000;
const SETTLE_MS: u32 = 4_000;
const SERVER_LIMIT: usize = 1_000;
const MIN_THRESHOLD: f64 = 3.0;
const MAX_THRESHOLD: f64 = 50.0;

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "ownerChange",
      title = "New owner",
      about = "Tell me when a server I am in gets a new owner",
      usual = true
   )]
   owner_change: bool,
   #[option(
      key = "rename",
      title = "Server renamed",
      about = "Tell me when a server I am in gets a new name",
      usual = true
   )]
   rename:       bool,
   #[option(
      key = "vanity",
      title = "Custom invite link changed",
      about = "Tell me when a server's custom invite link changes or is removed",
      usual = true
   )]
   vanity:       bool,
   #[option(
      key = "nuke",
      title = "Mass deletions",
      about = "Tell me when many channels or roles of one server are deleted within a minute, which often means it was hacked",
      usual = true
   )]
   nuke:         bool,
   #[option(
      key = "threshold",
      title = "Deletions that count as mass",
      about = "How many channels or roles deleted within a minute trigger the alert, from 3 to 50",
      usual = 5.0
   )]
   threshold:    f64,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Load,
   GuildCreate,
   GuildUpdate,
   GuildDelete,
   ChannelDelete,
   RoleDelete,
   OwnEdit,
   OwnChannelDelete,
   OwnGuildDelete,
   Flush,
}

#[derive(Clone, Default)]
struct Snapshot {
   name:   Option<String>,
   owner:  Option<u64>,
   vanity: Option<Option<String>>,
}

#[derive(Default)]
struct Deletions {
   channels:   Vec<u64>,
   roles:      Vec<u64>,
   alerted_at: u64,
}

struct Alert {
   guild: u64,
   at:    u64,
   title: String,
   body:  String,
}

#[derive(Default)]
struct State {
   me:         Option<u64>,
   servers:    HashMap<u64, Snapshot>,
   deletions:  HashMap<u64, Deletions>,
   own_edits:  HashMap<u64, u64>,
   own_delete: u64,
   pending:    Vec<Alert>,
   hooks:      Vec<Listener>,
   watchers:   Vec<rest::Watch>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn snowflake(value: &Tree) -> Option<u64> {
   match value.sort() {
      Kind::Text => value.as_text()?.trim().parse().ok(),
      _ => value.as_id(),
   }
   .filter(|id| *id != 0)
}

fn cell_text(rows: &Table, row: usize, column: usize) -> Option<String> {
   match rows.rows.get(row)?.get(column)? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Whole(number) => Some(number.to_string()),
      Cell::Bytes(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Number(_) | Cell::Nothing => None,
   }
}

fn key_id(key: &str) -> Option<u64> {
   key.rsplit(':')
      .next()?
      .trim()
      .parse()
      .ok()
      .filter(|id| *id != 0)
}

fn field(guild: &Tree, key: &str) -> Option<Tree> {
   guild
      .at("properties")
      .and_then(|properties| properties.field(key))
      .or_else(|| guild.field(key))
}

fn text_of(value: &Tree) -> Option<String> {
   value.as_text().filter(|text| !text.trim().is_empty())
}

fn snapshot_of(guild: &Tree) -> Snapshot {
   Snapshot {
      name:   field(guild, "name").as_ref().and_then(text_of),
      owner:  field(guild, "owner_id").as_ref().and_then(snowflake),
      vanity: field(guild, "vanity_url_code").map(|code| {
         if code.sort() == Kind::Nothing {
            None
         } else {
            text_of(&code)
         }
      }),
   }
}

fn guild_of_path(path: &str) -> Option<u64> {
   let rest = path.strip_prefix("/guilds/")?;
   rest
      .split(['/', '?'])
      .next()?
      .parse()
      .ok()
      .filter(|id| *id != 0)
}

async fn learn_all() {
   let extract = |path: &str| format!("json_extract(CAST(v AS TEXT), '$.properties.{path}')");
   let query = format!(
      "SELECT k, {}, {}, {}, json_type(CAST(v AS TEXT), '$.properties.vanity_url_code') FROM guilds",
      extract("name"),
      extract("owner_id"),
      extract("vanity_url_code"),
   );
   let rows = match past::ask(query, Vec::new()).await {
      Ok(rows) => rows,
      Err(err) => {
         app::warn(&format!("could not read servers: {err}"));
         return;
      },
   };
   let mut learned = HashMap::new();
   for row in 0..rows.rows.len() {
      let Some(id) = cell_text(&rows, row, 0).and_then(|key| key_id(&key)) else {
         continue;
      };
      let vanity =
         cell_text(&rows, row, 4).map(|_| cell_text(&rows, row, 3).filter(|code| !code.is_empty()));
      learned.insert(id, Snapshot {
         name: cell_text(&rows, row, 1).filter(|name| !name.trim().is_empty()),
         owner: cell_text(&rows, row, 2).and_then(|owner| owner.parse().ok()),
         vanity,
      });
   }
   STATE.with_borrow_mut(|state| {
      for (id, snapshot) in learned {
         if state.servers.len() < SERVER_LIMIT || state.servers.contains_key(&id) {
            state.servers.entry(id).or_insert(snapshot);
         }
      }
   });
}

fn remember(guild: u64, snapshot: Snapshot) {
   STATE.with_borrow_mut(|state| {
      if state.servers.len() >= SERVER_LIMIT && !state.servers.contains_key(&guild) {
         return;
      }
      let known = state.servers.entry(guild).or_default();
      if snapshot.name.is_some() {
         known.name = snapshot.name;
      }
      if snapshot.owner.is_some() {
         known.owner = snapshot.owner;
      }
      if snapshot.vanity.is_some() {
         known.vanity = snapshot.vanity;
      }
   });
}

async fn person(user: u64) -> String {
   let rows = past::ask(
      "SELECT json_extract(CAST(v AS TEXT), '$.global_name'), \
       json_extract(CAST(v AS TEXT), '$.username') FROM users WHERE k = ? LIMIT 1"
         .to_owned(),
      vec![format!("{user:020}")],
   )
   .await;
   rows
      .ok()
      .and_then(|rows| {
         let display = cell_text(&rows, 0, 0).filter(|name| !name.trim().is_empty());
         let username = cell_text(&rows, 0, 1).filter(|name| !name.trim().is_empty());
         match (display, username) {
            (Some(display), Some(username)) if display != username => {
               Some(format!("{display} (@{username})"))
            },
            (_, Some(username)) => Some(format!("@{username}")),
            (display, None) => display,
         }
      })
      .unwrap_or_else(|| format!("user {user}"))
}

fn server_label(snapshot: &Snapshot) -> String {
   snapshot.name.as_ref().map_or_else(
      || "A server you are in".to_owned(),
      |name| format!("\"{name}\""),
   )
}

fn queue(guild: u64, title: String, body: String) {
   STATE.with_borrow_mut(|state| {
      state.pending.push(Alert {
         guild,
         at: app::clock(),
         title,
         body,
      });
   });
   app::later(Hook::Flush, guild);
}

async fn guild_updated(json: &Tree, guild: u64) {
   let fresh = snapshot_of(json);
   let (old, me) = STATE.with_borrow(|state| (state.servers.get(&guild).cloned(), state.me));
   remember(guild, fresh.clone());
   let Some(old) = old else {
      return;
   };
   let options = Options::load();
   let label = server_label(&old);
   let i_own = me.is_some() && old.owner == me;
   if options.owner_change
      && let (Some(before), Some(after)) = (old.owner, fresh.owner)
      && before != after
      && Some(before) != me
      && Some(after) != me
   {
      let body = format!(
         "{label} now belongs to {} instead of {}. If nobody announced this, the server may have \
          been taken over. Be careful with its links and announcements.",
         person(after).await,
         person(before).await,
      );
      queue(guild, "Server has a new owner".to_owned(), body);
   }
   if i_own {
      return;
   }
   if options.rename
      && let (Some(before), Some(after)) = (&old.name, &fresh.name)
      && before != after
   {
      queue(
         guild,
         "Server renamed".to_owned(),
         format!("\"{before}\" is now called \"{after}\"."),
      );
   }
   if options.vanity
      && let (Some(before), Some(after)) = (&old.vanity, &fresh.vanity)
      && before != after
   {
      let body = match (before, after) {
         (Some(before), Some(after)) => {
            format!(
               "{label} changed its invite link from discord.gg/{before} to discord.gg/{after}."
            )
         },
         (Some(before), None) => {
            format!(
               "{label} no longer has the invite link discord.gg/{before}. Someone else could now take \
             that link, so don't trust it anymore."
            )
         },
         (None, Some(after)) => format!("{label} now has the invite link discord.gg/{after}."),
         (None, None) => return,
      };
      queue(guild, "Server invite link changed".to_owned(), body);
   }
}

fn deleted(guild: u64, role: bool) {
   let at = app::clock();
   let options = Options::load();
   if !options.nuke {
      return;
   }
   let threshold = options.threshold.clamp(MIN_THRESHOLD, MAX_THRESHOLD);
   let hit = STATE.with_borrow_mut(|state| {
      if state.own_delete != 0 && at.saturating_sub(state.own_delete) <= NUKE_WINDOW_MS {
         return None;
      }
      if state.deletions.len() >= SERVER_LIMIT && !state.deletions.contains_key(&guild) {
         state.deletions.retain(|_, seen| {
            seen
               .channels
               .last()
               .or(seen.roles.last())
               .is_some_and(|last| at.saturating_sub(*last) <= NUKE_WINDOW_MS)
         });
      }
      let seen = state.deletions.entry(guild).or_default();
      if role {
         seen.roles.push(at);
      } else {
         seen.channels.push(at);
      }
      seen
         .channels
         .retain(|when| at.saturating_sub(*when) <= NUKE_WINDOW_MS);
      seen
         .roles
         .retain(|when| at.saturating_sub(*when) <= NUKE_WINDOW_MS);
      let total = seen.channels.len() + seen.roles.len();
      let reached = f64::from(u32::try_from(total).unwrap_or(u32::MAX)) >= threshold;
      if !reached || at.saturating_sub(seen.alerted_at) < NUKE_COOLDOWN_MS {
         return None;
      }
      seen.alerted_at = at;
      Some((seen.channels.len(), seen.roles.len()))
   });
   let Some((channels, roles)) = hit else {
      return;
   };
   let label = STATE
      .with_borrow(|state| state.servers.get(&guild).map(server_label))
      .unwrap_or_else(|| "A server you are in".to_owned());
   let count = |amount: usize, one: &str, many: &str| {
      if amount == 1 {
         format!("1 {one}")
      } else {
         format!("{amount} {many}")
      }
   };
   let what = match (channels, roles) {
      (0, roles) => count(roles, "role", "roles"),
      (channels, 0) => count(channels, "channel", "channels"),
      (channels, roles) => {
         format!(
            "{} and {}",
            count(channels, "channel", "channels"),
            count(roles, "role", "roles")
         )
      },
   };
   queue(
      guild,
      "Server may be getting nuked".to_owned(),
      format!(
         "{label}: {what} were deleted within a minute. The server or one of its admins may have been \
          hacked. Don't trust new links, bots or announcements from it."
      ),
   );
}

async fn flush() {
   app::sleep(SETTLE_MS).await;
   let at = app::clock();
   let ready = STATE.with_borrow_mut(|state| {
      let (ready, waiting): (Vec<_>, Vec<_>) = std::mem::take(&mut state.pending)
         .into_iter()
         .partition(|alert| at.saturating_sub(alert.at) >= u64::from(SETTLE_MS) - 500);
      state.pending = waiting;
      ready
         .into_iter()
         .filter(|alert| {
            state
               .own_edits
               .get(&alert.guild)
               .is_none_or(|edited| alert.at.abs_diff(*edited) > OWN_CHANGE_MS)
         })
         .collect::<Vec<_>>()
   });
   for alert in ready {
      screen::notify(&Note::new(&alert.title, &alert.body));
   }
}

fn route(method: Method, prefix: &str) -> Route {
   Route::to(Target::Path(prefix.to_owned())).only(method)
}

struct ServerTakeoverAlert;

#[velacord_sdk::plugin(
   tags: Hook,
   options: Options,
   description: "Warns you when a server you are in gets a new owner, name or invite link, or loses many channels or roles at once",
   version: "1.0.0",
   author: "Velacord",
)]
impl Plugin for ServerTakeoverAlert {
   async fn start() -> Result<(), String> {
      let all = Only::ALL;
      let mut hooks = Vec::new();
      for (hook, event) in [
         (Hook::GuildCreate, Event::GuildCreate.name()),
         (Hook::GuildUpdate, "GUILD_UPDATE"),
         (Hook::GuildDelete, Event::GuildDelete.name()),
         (Hook::ChannelDelete, Event::ChannelDelete.name()),
         (Hook::RoleDelete, "GUILD_ROLE_DELETE"),
      ] {
         match events::listen(hook, event, all) {
            Ok(subscription) => hooks.push(subscription),
            Err(err) => app::note(&format!("{event} is not tracked: {}", err.name())),
         }
      }
      let watchers = vec![
         rest::follow(Hook::OwnEdit, &route(Method::Patch, "/guilds/")),
         rest::follow(Hook::OwnChannelDelete, &route(Method::Delete, "/channels/")),
         rest::follow(Hook::OwnGuildDelete, &route(Method::Delete, "/guilds/")),
      ];
      STATE.with_borrow_mut(|state| {
         state.me = app::me();
         state.hooks = hooks;
         state.watchers = watchers;
      });
      app::later(Hook::Load, 0);
      Ok(())
   }

   async fn later(tag: Hook, _id: u64) {
      match tag {
         Hook::Load => learn_all().await,
         Hook::Flush => flush().await,
         _ => {},
      }
   }

   async fn answered(tag: Hook, request: Request, _status: u16, _body: &Tree) {
      let at = app::clock();
      match tag {
         Hook::OwnEdit => {
            if let Some(guild) = request.guild.or_else(|| guild_of_path(&request.path)) {
               STATE.with_borrow_mut(|state| {
                  state
                     .own_edits
                     .retain(|_, when| at.saturating_sub(*when) <= OWN_CHANGE_MS);
                  state.own_edits.insert(guild, at);
               });
            }
         },
         Hook::OwnChannelDelete => {
            let path = request.path.split('?').next().unwrap_or(&request.path);
            if path
               .strip_prefix("/channels/")
               .is_some_and(|rest| !rest.contains('/'))
            {
               STATE.with_borrow_mut(|state| state.own_delete = at);
            }
         },
         Hook::OwnGuildDelete => {
            if request.path.contains("/roles/") {
               STATE.with_borrow_mut(|state| state.own_delete = at);
            }
         },
         _ => {},
      }
   }

   async fn heard(tag: Hook, payload: &Heard) {
      let json = payload;
      match tag {
         Hook::GuildCreate => {
            if json.truth("unavailable") == Some(true) {
               return;
            }
            if let Some(guild) = json
               .at("id")
               .as_ref()
               .and_then(snowflake)
               .or_else(|| payload.guild())
            {
               remember(guild, snapshot_of(&json));
            }
         },
         Hook::GuildUpdate => {
            if let Some(guild) = json
               .at("id")
               .as_ref()
               .and_then(snowflake)
               .or_else(|| payload.guild())
            {
               guild_updated(&json, guild).await;
            }
         },
         Hook::GuildDelete => {
            if json.truth("unavailable") == Some(true) {
               return;
            }
            if let Some(guild) = json
               .at("id")
               .as_ref()
               .and_then(snowflake)
               .or_else(|| payload.guild())
            {
               STATE.with_borrow_mut(|state| {
                  state.servers.remove(&guild);
                  state.deletions.remove(&guild);
               });
            }
         },
         Hook::ChannelDelete | Hook::RoleDelete => {
            let guild = payload
               .guild()
               .or_else(|| json.at("guild_id").as_ref().and_then(snowflake));
            if let Some(guild) = guild {
               deleted(guild, tag == Hook::RoleDelete);
            }
         },
         _ => {},
      }
   }
}
