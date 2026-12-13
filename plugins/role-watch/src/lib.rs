use std::{
   cell::RefCell,
   collections::{
      BTreeSet,
      HashMap,
   },
};

use velacord::plugin::{
   discord::{
      Endpoint,
      Interceptor,
      Pattern,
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
   json::Value,
   log::{
      Level,
      write,
   },
   stores::{
      Cell,
      sql,
   },
   ui::notify,
};
use velacord_sdk::Event;

const OWN_CHANGE_MS: u64 = 60_000;
const SETTLE_MS: u32 = 3_000;
const NOT_READY_RETRY_MS: u32 = 10_000;
const GUILD_LEARN_DELAY_MS: u32 = 5_000;
const MAX_LISTED: usize = 4;

const ADMINISTRATOR: u64 = 1 << 3;
const NOTABLE: &[(u64, &str, bool)] = &[
   (1 << 3, "administrator", true),
   (1 << 5, "manage the server", true),
   (1 << 28, "manage roles", true),
   (1 << 29, "manage webhooks", true),
   (1 << 4, "manage channels", true),
   (1 << 2, "ban members", true),
   (1 << 1, "kick members", true),
   (1 << 17, "mention @everyone", true),
   (1 << 40, "time out members", false),
   (1 << 13, "delete other people's messages", false),
   (1 << 27, "change other people's nicknames", false),
   (1 << 24, "move people in voice", false),
   (1 << 7, "see the audit log", false),
   (1 << 30, "manage emojis and stickers", false),
];

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "added",
      title = "New roles",
      description = "Tell you when a server gives you a role",
      default = true
   )]
   added:        bool,
   #[setting(
      key = "removed",
      title = "Lost roles",
      description = "Tell you when a server takes a role away from you",
      default = true
   )]
   removed:      bool,
   #[setting(
      key = "strongOnly",
      title = "Only roles with strong rights",
      description = "Only tell you about roles that can manage, ban, kick or ping everyone",
      default = false
   )]
   strong_only:  bool,
   #[setting(
      key = "permissions",
      title = "Changed rights",
      description = "Tell you when the rights of a role you have change",
      default = true
   )]
   permissions:  bool,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Learn,
   GuildCreate,
   LearnGuild,
   MemberUpdate,
   RoleCreate,
   RoleUpdate,
   RoleDelete,
   OwnChange,
}

#[derive(Clone)]
struct Role {
   name:  String,
   perms: u64,
}

#[derive(Default)]
struct Server {
   name:     String,
   my_roles: Option<BTreeSet<u64>>,
   roles:    HashMap<u64, Role>,
}

#[derive(Default)]
struct State {
   servers:    HashMap<u64, Server>,
   own_change: HashMap<u64, u64>,
   hooks:      Vec<Subscription>,
   observers:  Vec<Interceptor>,
   learned:    bool,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn number(value: &Value) -> Option<u64> {
   value.unsigned().or_else(|| value.text()?.trim().parse().ok())
}

fn text_of(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Integer(number) => Some(number.to_string()),
      _ => None,
   }
}

fn parse_role(role: &Value) -> Option<(u64, Role)> {
   let id = number(&role.get("id")?)?;
   let name = role.get("name").and_then(|name| name.text()).unwrap_or_default();
   let perms = role.get("permissions").and_then(|perms| number(&perms)).unwrap_or(0);
   Some((id, Role { name, perms }))
}

fn roles_of(list: Option<Value>) -> HashMap<u64, Role> {
   list.map(|list| list.items().iter().filter_map(parse_role).collect()).unwrap_or_default()
}

fn ids_of(list: &Value) -> BTreeSet<u64> {
   list.items().iter().filter_map(number).collect()
}

fn server_name(guild: &Value) -> String {
   guild
      .get("properties")
      .and_then(|properties| properties.get("name"))
      .or_else(|| guild.get("name"))
      .and_then(|name| name.text())
      .unwrap_or_else(|| "a server".to_owned())
}

async fn learn_guild_from_cache(guild: u64, me: u64) {
   let Ok(rows) = sql(
      "SELECT CAST(v AS TEXT) FROM guilds WHERE k = ? LIMIT 1".to_owned(),
      vec![format!("{guild:020}")],
   )
   .await
   else {
      return;
   };
   let Some(value) = rows.rows.first().and_then(|row| text_of(row.first())).and_then(|text| Value::parse(&text))
   else {
      return;
   };
   let my_roles = sql(
      "SELECT json_extract(CAST(v AS TEXT), '$.roles') FROM members WHERE k = ? LIMIT 1".to_owned(),
      vec![format!("{guild:020}:{me:020}")],
   )
   .await
   .ok()
   .and_then(|rows| text_of(rows.rows.first()?.first()))
   .and_then(|text| Value::parse(&text))
   .map(|list| ids_of(&list));
   let server = Server {
      name: server_name(&value),
      my_roles,
      roles: roles_of(value.get("roles")),
   };
   STATE.with_borrow_mut(|state| {
      let entry = state.servers.entry(guild).or_default();
      entry.name = server.name;
      if entry.roles.is_empty() {
         entry.roles = server.roles;
      }
      if entry.my_roles.is_none() {
         entry.my_roles = server.my_roles;
      }
   });
}

async fn learn_everything() {
   let me = loop {
      if let Some(me) = current_user() {
         break me;
      }
      sleep(NOT_READY_RETRY_MS).await;
   };
   let guilds = match sql("SELECT k FROM guilds".to_owned(), Vec::new()).await {
      Ok(rows) => rows
         .rows
         .iter()
         .filter_map(|row| text_of(row.first())?.trim().parse::<u64>().ok())
         .collect::<Vec<_>>(),
      Err(err) => {
         write(Level::Warn, &format!("role-watch: reading servers: {err}"));
         Vec::new()
      },
   };
   for guild in guilds {
      learn_guild_from_cache(guild, me).await;
   }
   STATE.with_borrow_mut(|state| state.learned = true);
}

fn listed(names: &[String]) -> String {
   let shown = names.iter().take(MAX_LISTED).cloned().collect::<Vec<_>>();
   let rest = names.len().saturating_sub(MAX_LISTED);
   let mut text = match shown.len() {
      0 => String::new(),
      1 => shown[0].clone(),
      count => format!("{} and {}", shown[..count - 1].join(", "), shown[count - 1]),
   };
   if rest > 0 {
      text.push_str(&format!(" and {rest} more"));
   }
   text
}

fn rights(perms: u64, strong_only: bool) -> Vec<String> {
   if perms & ADMINISTRATOR != 0 {
      return vec!["administrator (everything)".to_owned()];
   }
   NOTABLE
      .iter()
      .filter(|(bit, _, strong)| perms & bit != 0 && (*strong || !strong_only))
      .map(|(_, name, _)| (*name).to_owned())
      .collect()
}

fn strong(perms: u64) -> bool {
   NOTABLE.iter().any(|(bit, _, strong)| *strong && perms & bit != 0)
}

fn changed_here_recently(guild: u64) -> bool {
   STATE.with_borrow(|state| {
      state
         .own_change
         .get(&guild)
         .is_some_and(|at| now().saturating_sub(*at) < OWN_CHANGE_MS)
   })
}

fn role_label(role: Option<&Role>, id: u64) -> String {
   role
      .map(|role| role.name.clone())
      .filter(|name| !name.trim().is_empty())
      .map_or_else(|| format!("A role ({id})"), |name| format!("@{name}"))
}

async fn member_updated(json: Value) {
   let Some(me) = current_user() else {
      return;
   };
   let Some(user) = json.get("user").and_then(|user| number(&user.get("id")?)) else {
      return;
   };
   if user != me {
      return;
   }
   let Some(guild) = json.get("guild_id").and_then(|id| number(&id)) else {
      return;
   };
   let Some(now_roles) = json.get("roles").map(|roles| ids_of(&roles)) else {
      return;
   };
   let before = STATE.with_borrow_mut(|state| {
      let learned = state.learned;
      let server = state.servers.entry(guild).or_default();
      let before = server.my_roles.replace(now_roles.clone());
      before.filter(|_| learned)
   });
   let Some(before) = before else {
      return;
   };
   let added = now_roles.difference(&before).copied().collect::<Vec<_>>();
   let removed = before.difference(&now_roles).copied().collect::<Vec<_>>();
   if added.is_empty() && removed.is_empty() {
      return;
   }
   sleep(SETTLE_MS).await;
   if changed_here_recently(guild) {
      return;
   }
   let options = Options::load();
   let (server_name, added_roles, removed_roles) = STATE.with_borrow(|state| {
      let server = state.servers.get(&guild);
      let look = |id: &u64| (*id, server.and_then(|server| server.roles.get(id)).cloned());
      (
         server.map(|server| server.name.clone()).filter(|name| !name.is_empty()),
         added.iter().map(look).collect::<Vec<_>>(),
         removed.iter().map(look).collect::<Vec<_>>(),
      )
   });
   let server_name = server_name.unwrap_or_else(|| "a server".to_owned());
   if options.added {
      let perms = added_roles.iter().fold(0, |all, (_, role)| all | role.as_ref().map_or(0, |role| role.perms));
      if !options.strong_only || strong(perms) {
         let names = added_roles.iter().map(|(id, role)| role_label(role.as_ref(), *id)).collect::<Vec<_>>();
         let strong_rights = rights(perms, true);
         let body = if strong_rights.is_empty() {
            listed(&names)
         } else {
            format!(
               "{}. It lets you {}. If you didn't expect this, be careful: scammers hand out strong roles to get people to add bots or run commands for them.",
               listed(&names),
               listed(&strong_rights)
            )
         };
         let title = if names.len() == 1 {
            format!("You got a new role in {server_name}")
         } else {
            format!("You got {} new roles in {server_name}", names.len())
         };
         notify(&title, Some(&body), false);
      }
   }
   if options.removed {
      let perms = removed_roles.iter().fold(0, |all, (_, role)| all | role.as_ref().map_or(0, |role| role.perms));
      if !options.strong_only || strong(perms) {
         let names = removed_roles.iter().map(|(id, role)| role_label(role.as_ref(), *id)).collect::<Vec<_>>();
         let title = if names.len() == 1 {
            format!("You lost a role in {server_name}")
         } else {
            format!("You lost {} roles in {server_name}", names.len())
         };
         notify(&title, Some(&listed(&names)), false);
      }
   }
}

async fn role_updated(json: Value) {
   let Some(guild) = json.get("guild_id").and_then(|id| number(&id)) else {
      return;
   };
   let Some((id, role)) = json.get("role").as_ref().and_then(parse_role) else {
      return;
   };
   let (before, mine, server_name) = STATE.with_borrow_mut(|state| {
      let learned = state.learned;
      let server = state.servers.entry(guild).or_default();
      let before = server.roles.insert(id, role.clone()).filter(|_| learned);
      let mine = id == guild || server.my_roles.as_ref().is_some_and(|roles| roles.contains(&id));
      (before, mine, server.name.clone())
   });
   let Some(before) = before else {
      return;
   };
   if !mine || before.perms == role.perms {
      return;
   }
   let options = Options::load();
   if !options.permissions {
      return;
   }
   let gained = rights(role.perms & !before.perms, options.strong_only);
   let lost = rights(before.perms & !role.perms, options.strong_only);
   if gained.is_empty() && lost.is_empty() {
      return;
   }
   sleep(SETTLE_MS).await;
   if changed_here_recently(guild) {
      return;
   }
   let server_name = if server_name.is_empty() {
      "a server".to_owned()
   } else {
      server_name
   };
   let role_name = if id == guild {
      "@everyone".to_owned()
   } else {
      role_label(Some(&role), id)
   };
   let mut parts = Vec::new();
   if !gained.is_empty() {
      parts.push(format!("You can now {}.", listed(&gained)));
   }
   if !lost.is_empty() {
      parts.push(format!("You can no longer {}.", listed(&lost)));
   }
   notify(
      &format!("The rights of your role {role_name} in {server_name} changed"),
      Some(&parts.join(" ")),
      false,
   );
}

fn guild_route(method: velacord::plugin::discord::Method) -> Route {
   Route {
      method:   Some(method),
      endpoint: Endpoint::Path(Pattern {
         prefix: "/guilds/".to_owned(),
         suffix: None,
      }),
   }
}

fn touched_guild(path: &str) -> Option<u64> {
   let rest = path.strip_prefix("/guilds/")?;
   let (guild, tail) = rest.split_once('/')?;
   let tail = tail.split('?').next().unwrap_or("");
   (tail.starts_with("roles") || tail.starts_with("members")).then(|| guild.parse().ok())?
}

struct RoleWatch;

#[velacord_sdk::plugin(
   grants: [gateway, discord_read],
   settings: Options,
   tags: Hook,
   description: "Tells you when a server gives you a role, takes one away, or changes what your roles allow",
   version: "1.0.0",
   author: "Velacord",
)]
impl Plugin for RoleWatch {
   async fn init() -> Result<(), String> {
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = Vec::new();
      for (hook, event) in [
         (Hook::GuildCreate, Event::GuildCreate.name()),
         (Hook::MemberUpdate, Event::GuildMemberUpdate.name()),
         (Hook::RoleCreate, "GUILD_ROLE_CREATE"),
         (Hook::RoleUpdate, "GUILD_ROLE_UPDATE"),
         (Hook::RoleDelete, "GUILD_ROLE_DELETE"),
      ] {
         match subscribe(hook.into(), event, all) {
            Ok(subscription) => hooks.push(subscription),
            Err(err) => write(Level::Info, &format!("role-watch: no {event}: {err:?}")),
         }
      }
      if hooks.is_empty() {
         return Err("no server events".to_owned());
      }
      let observers = [
         velacord::plugin::discord::Method::Patch,
         velacord::plugin::discord::Method::Put,
         velacord::plugin::discord::Method::Delete,
         velacord::plugin::discord::Method::Post,
      ]
      .into_iter()
      .map(|method| observe(Hook::OwnChange.into(), &guild_route(method)))
      .collect();
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.observers = observers;
      });
      defer(Hook::Learn.into(), 0);
      Ok(())
   }

   async fn deferred(tag: Hook, id: u64) {
      match tag {
         Hook::Learn => learn_everything().await,
         Hook::LearnGuild => {
            sleep(GUILD_LEARN_DELAY_MS).await;
            if let Some(me) = current_user() {
               learn_guild_from_cache(id, me).await;
            }
         },
         _ => {},
      }
   }

   async fn gateway_event(tag: Hook, payload: &Payload) {
      let json = payload.json();
      match tag {
         Hook::GuildCreate => {
            let Some(guild) = json.get("id").and_then(|id| number(&id)) else {
               return;
            };
            let known = STATE.with_borrow(|state| state.servers.contains_key(&guild));
            if !known {
               defer(Hook::LearnGuild.into(), guild);
            }
         },
         Hook::MemberUpdate => member_updated(json).await,
         Hook::RoleCreate => {
            let Some(guild) = json.get("guild_id").and_then(|id| number(&id)) else {
               return;
            };
            if let Some((id, role)) = json.get("role").as_ref().and_then(parse_role) {
               STATE.with_borrow_mut(|state| state.servers.entry(guild).or_default().roles.insert(id, role));
            }
         },
         Hook::RoleUpdate => role_updated(json).await,
         Hook::RoleDelete => {
            let guild = json.get("guild_id").and_then(|id| number(&id));
            let role = json.get("role_id").and_then(|id| number(&id));
            if let (Some(guild), Some(role)) = (guild, role) {
               STATE.with_borrow_mut(|state| {
                  if let Some(server) = state.servers.get_mut(&guild) {
                     server.roles.remove(&role);
                     if let Some(mine) = server.my_roles.as_mut() {
                        mine.remove(&role);
                     }
                  }
               });
            }
         },
         _ => {},
      }
   }

   async fn discord_response(tag: Hook, request: Request, status: u16, _body: &Body) {
      if tag != Hook::OwnChange || !(200..300).contains(&status) {
         return;
      }
      if let Some(guild) = request.guild.or_else(|| touched_guild(&request.path)) {
         STATE.with_borrow_mut(|state| state.own_change.insert(guild, now()));
      }
   }
}
