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
      defer,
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
   ui::{
      Decorator,
      Piece,
      Rendered,
      current_place,
      decorate,
   },
};
use velacord_sdk::{
   Decoration,
   Event,
};

const WATCH_MS: u32 = 500;
const CACHE_LIMIT: usize = 20_000;
const OPAQUE: u32 = 0xFF00_0000;

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "chatMentions",
      title = "Chat mentions and voice",
      description = "Show role colors in chat mentions and voice channels",
      default = true
   )]
   chat_mentions: bool,
   #[setting(
      key = "memberList",
      title = "Member list role headers",
      description = "Show role colors in member list role headers",
      default = true
   )]
   member_list:   bool,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Mention,
   Load,
   Watch,
   MemberUpdate,
   RoleUpdate,
   Roles,
}

#[derive(Default)]
struct State {
   colors:    HashMap<(u64, u64), Found>,
   roles:     HashMap<u64, u32>,
   pending:   Vec<(u64, u64)>,
   queued:    HashSet<(u64, u64)>,
   guild:     Option<u64>,
   watching:  bool,
   decorator: Option<Decorator>,
   hooks:     Vec<Subscription>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
   static SWITCHES: RefCell<Option<(bool, bool)>> = const { RefCell::new(None) };
}

fn switches() -> (bool, bool) {
   SWITCHES.with_borrow_mut(|on| {
      *on.get_or_insert_with(|| {
         let options = Options::load();
         (options.chat_mentions, options.member_list)
      })
   })
}

fn invalidate(user: Option<u64>) {
   STATE.with_borrow(|state| {
      if let Some(decorator) = &state.decorator {
         decorator.invalidate(user);
      }
   });
}

fn text_of(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Integer(number) => Some(number.to_string()),
      _ => None,
   }
}

async fn row(table: &str, key: String) -> Option<Value> {
   let rows = sql(format!("SELECT CAST(v AS TEXT) FROM {table} WHERE k = ? LIMIT 1"), vec![key])
      .await
      .ok()?;
   Value::parse(&text_of(rows.rows.first()?.first())?)
}

fn id_of(value: &Value) -> Option<u64> {
   value.unsigned().or_else(|| value.text()?.parse().ok())
}

fn role_color(role: &Value) -> u32 {
   let direct = role.get("color").and_then(|color| color.unsigned());
   let nested = role
      .get("colors")
      .and_then(|colors| colors.get("primary_color"))
      .and_then(|color| color.unsigned());
   direct
      .filter(|color| *color != 0)
      .or(nested)
      .and_then(|color| u32::try_from(color).ok())
      .unwrap_or(0)
}

#[derive(Clone)]
struct Found {
   color: Option<u32>,
   extra: Vec<u32>,
   role:  bool,
}

fn role_extra(role: &Value) -> Vec<u32> {
   let Some(colors) = role.get("colors") else {
      return Vec::new();
   };
   ["secondary_color", "tertiary_color"]
      .iter()
      .filter_map(|key| colors.get(key).and_then(|color| color.unsigned()))
      .filter_map(|color| u32::try_from(color).ok())
      .collect()
}

async fn all_roles() -> HashMap<u64, u32> {
   let mut found = HashMap::new();
   let Ok(rows) = sql("SELECT CAST(v AS TEXT) FROM guilds".to_owned(), Vec::new()).await else {
      return found;
   };
   for row in &rows.rows {
      let Some(server) = text_of(row.first()).as_deref().and_then(Value::parse) else {
         continue;
      };
      let Some(roles) = server.get("roles") else {
         continue;
      };
      for role in roles.items() {
         if let Some(id) = role.get("id").as_ref().and_then(id_of) {
            found.insert(id, role_color(&role));
         }
      }
   }
   found
}

async fn load(guild: u64, id: u64) -> Found {
   let server = row("guilds", format!("{guild:020}")).await;
   let roles = server.as_ref().and_then(|server| server.get("roles")).map(|roles| roles.items()).unwrap_or_default();
   if let Some(role) = roles.iter().find(|role| role.get("id").as_ref().and_then(id_of) == Some(id)) {
      let color = role_color(role);
      return Found {
         color: (color != 0).then_some(color),
         extra: Vec::new(),
         role:  true,
      };
   }
   let (color, extra) = member_color(guild, id, &roles).await.unzip();
   Found {
      color,
      extra: extra.unwrap_or_default(),
      role: false,
   }
}

async fn member_color(guild: u64, user: u64, roles: &[Value]) -> Option<(u32, Vec<u32>)> {
   let member = row("members", format!("{guild:020}:{user:020}")).await?;
   let held = member
      .get("roles")
      .map(|roles| roles.items().iter().filter_map(id_of).collect::<HashSet<_>>())
      .unwrap_or_default();
   if held.is_empty() {
      return None;
   }
   roles
      .iter()
      .filter_map(|role| {
         let id = role.get("id").as_ref().and_then(id_of)?;
         if id == guild || !held.contains(&id) {
            return None;
         }
         let color = role_color(role);
         if color == 0 {
            return None;
         }
         let position = role.get("position").and_then(|position| position.integer()).unwrap_or(0);
         Some((position, id, color, role))
      })
      .max_by(|left, right| left.0.cmp(&right.0).then(right.1.cmp(&left.1)))
      .map(|(_, _, color, role)| (color, role_extra(role)))
}

struct RoleColorEverywhere;

#[velacord_sdk::plugin(
   grants: [gateway],
   settings: Options,
   tags: Hook,
   description: "Shows role colors in chat mentions, voice channels and member list role headers",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for RoleColorEverywhere {
   async fn init() -> Result<(), String> {
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = Vec::new();
      for (hook, event) in [
         (Hook::MemberUpdate, Event::GuildMemberUpdate.name()),
         (Hook::RoleUpdate, "GUILD_ROLE_UPDATE"),
      ] {
         match subscribe(hook.into(), event, all) {
            Ok(subscription) => hooks.push(subscription),
            Err(err) => write(Level::Info, &format!("role-color-everywhere: {event} is not tracked: {err:?}")),
         }
      }
      let decorator =
         decorate(Hook::Mention.into(), Decoration::MentionName.name(), 0).map_err(|err| err.name().to_owned())?;
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.decorator = Some(decorator);
      });
      defer(Hook::Roles.into(), 0);
      defer(Hook::Watch.into(), 0);
      Ok(())
   }

   fn render(_tag: Hook, id: u64) -> Option<Rendered> {
      let (mentions, groups) = switches();
      if !mentions && !groups {
         return None;
      }
      let (color, extra) = STATE.with_borrow_mut(|state| {
         if let Some(&color) = state.roles.get(&id) {
            return (groups && color != 0).then_some((color, Vec::new()));
         }
         let guild = state.guild?;
         match state.colors.get(&(guild, id)) {
            Some(found) if (if found.role { groups } else { mentions }) => {
               found.color.map(|color| (color, found.extra.clone()))
            },
            Some(_) => None,
            None => {
               if state.queued.insert((guild, id)) {
                  state.pending.push((guild, id));
                  defer(Hook::Load.into(), id);
               }
               None
            },
         }
      })?;
      Some(Rendered {
         pieces: extra
            .into_iter()
            .map(|stop| {
               Piece {
                  text:  String::new(),
                  color: Some(OPAQUE | stop),
                  icons: Vec::new(),
               }
            })
            .collect(),
         tint:   Some(OPAQUE | color),
      })
   }

   async fn deferred(tag: Hook, _id: u64) {
      match tag {
         Hook::Load => {
            let batch = STATE.with_borrow_mut(|state| std::mem::take(&mut state.pending));
            for (guild, user) in batch {
               let color = load(guild, user).await;
               STATE.with_borrow_mut(|state| {
                  if state.colors.len() >= CACHE_LIMIT {
                     state.colors.clear();
                  }
                  state.colors.insert((guild, user), color);
                  state.queued.remove(&(guild, user));
               });
               invalidate(Some(user));
            }
         },
         Hook::Roles => {
            let roles = all_roles().await;
            STATE.with_borrow_mut(|state| state.roles.extend(roles));
            invalidate(None);
         },
         Hook::Watch => {
            if STATE.with_borrow_mut(|state| std::mem::replace(&mut state.watching, true)) {
               return;
            }
            loop {
               let guild = current_place().guild;
               let moved = STATE.with_borrow_mut(|state| {
                  let moved = state.guild != guild;
                  state.guild = guild;
                  moved
               });
               if moved {
                  invalidate(None);
               }
               sleep(WATCH_MS).await;
            }
         },
         _ => {},
      }
   }

   async fn gateway_event(tag: Hook, payload: &Payload) {
      match tag {
         Hook::MemberUpdate => {
            let json = payload.json();
            let Some(user) = json.get("user").and_then(|user| user.get("id")).as_ref().and_then(id_of) else {
               return;
            };
            STATE.with_borrow_mut(|state| state.colors.retain(|(_, cached), _| *cached != user));
            invalidate(Some(user));
         },
         Hook::RoleUpdate => {
            let guild = payload.guild();
            let json = payload.json();
            if let Some(role) = json.get("role")
               && let Some(id) = role.get("id").as_ref().and_then(id_of)
            {
               let color = role_color(&role);
               STATE.with_borrow_mut(|state| state.roles.insert(id, color));
            }
            STATE.with_borrow_mut(|state| state.colors.retain(|(cached, _), _| Some(*cached) != guild));
            invalidate(None);
         },
         _ => {},
      }
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      SWITCHES.set(Some((options.chat_mentions, options.member_list)));
      invalidate(None);
   }
}
