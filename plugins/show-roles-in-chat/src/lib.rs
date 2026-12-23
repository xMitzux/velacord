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
      place_moved,
   },
};
use velacord_sdk::{
   Decoration,
   Event,
};

const BESIDE_ROLE_ICON: i32 = 100;
const WATCH_MS: u32 = 500;
const CACHE_LIMIT: usize = 20_000;
const PLAIN_COLOR: u32 = 0xFF94_9BA4;
const OPAQUE: u32 = 0xFF00_0000;

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "roleColors",
      title = "Use role colors",
      description = "Show the role name in the role's own color",
      default = true
   )]
   role_colors: bool,
   #[setting(key = "skipBots", title = "Skip bots", description = "Don't show roles for bot accounts", default = false)]
   skip_bots:   bool,
   #[setting(
      key = "skipRoles",
      title = "Roles to skip (role IDs)",
      description = "Role IDs separated by commas. The next highest role shows in their place",
      default = ""
   )]
   skip_roles:  String,
}

struct Cached {
   role_colors: bool,
   skip_bots:   bool,
   skip_roles:  HashSet<u64>,
}

impl From<Options> for Cached {
   fn from(options: Options) -> Self {
      Self {
         role_colors: options.role_colors,
         skip_bots:   options.skip_bots,
         skip_roles:  options
            .skip_roles
            .split(',')
            .filter_map(|id| id.trim().parse().ok())
            .collect(),
      }
   }
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Author,
   Load,
   Watch,
   MemberUpdate,
   RoleUpdate,
}

#[derive(Clone)]
struct Role {
   id:    u64,
   name:  String,
   color: u32,
}

#[derive(Clone)]
struct Facts {
   bot:   bool,
   roles: Vec<Role>,
}

#[derive(Default)]
struct State {
   facts:     HashMap<(u64, u64), Option<Facts>>,
   pending:   Vec<(u64, u64)>,
   queued:    HashSet<(u64, u64)>,
   guild:     Option<u64>,
   me:        Option<u64>,
   decorator: Option<Decorator>,
   hooks:     Vec<Subscription>,
   watching:  bool,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
   static SETTINGS: RefCell<Option<Cached>> = const { RefCell::new(None) };
}

fn with_settings<T>(read: impl FnOnce(&Cached) -> T) -> T {
   SETTINGS.with_borrow_mut(|cached| read(cached.get_or_insert_with(|| Options::load().into())))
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

async fn load(guild: u64, user: u64) -> Option<Facts> {
   let member = row("members", format!("{guild:020}:{user:020}")).await?;
   let held = member
      .get("roles")
      .map(|roles| roles.items().iter().filter_map(id_of).collect::<HashSet<_>>())
      .unwrap_or_default();
   let bot = row("users", format!("{user:020}"))
      .await
      .and_then(|account| account.get("bot")?.boolean())
      .unwrap_or(false);
   if held.is_empty() {
      return Some(Facts {
         bot,
         roles: Vec::new(),
      });
   }
   let server = row("guilds", format!("{guild:020}")).await?;
   let mut roles = server
      .get("roles")
      .map(|roles| roles.items())
      .unwrap_or_default()
      .iter()
      .filter_map(|role| {
         let id = role.get("id").as_ref().and_then(id_of)?;
         if id == guild || !held.contains(&id) {
            return None;
         }
         let position = role.get("position").and_then(|position| position.integer()).unwrap_or(0);
         let name = role.get("name")?.text()?;
         Some((position, Role {
            id,
            name,
            color: role_color(role),
         }))
      })
      .collect::<Vec<_>>();
   roles.sort_by(|left, right| right.0.cmp(&left.0).then(left.1.id.cmp(&right.1.id)));
   Some(Facts {
      bot,
      roles: roles.into_iter().map(|(_, role)| role).collect(),
   })
}

fn pick(facts: &Facts, settings: &Cached) -> Option<Piece> {
   if facts.bot && settings.skip_bots {
      return None;
   }
   let role = facts.roles.iter().find(|role| !settings.skip_roles.contains(&role.id))?;
   let color = if settings.role_colors && role.color != 0 { OPAQUE | role.color } else { PLAIN_COLOR };
   Some(Piece {
      text:  role.name.clone(),
      color: Some(color),
      icons: Vec::new(),
   })
}

struct ShowRolesInChat;

#[velacord_sdk::plugin(
   min_velacord: "2026.12.23.1200",
   grants: [gateway],
   settings: Options,
   tags: Hook,
   description: "Shows each person's highest role next to their name in server chats",
   version: "1.0.3",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for ShowRolesInChat {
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
            Err(err) => write(Level::Info, &format!("show-roles-in-chat: {event} is not tracked: {err:?}")),
         }
      }
      let decorator = decorate(Hook::Author.into(), Decoration::AuthorRole.name(), BESIDE_ROLE_ICON)
         .or_else(|_| decorate(Hook::Author.into(), Decoration::AuthorName.name(), BESIDE_ROLE_ICON))
         .map_err(|err| err.name().to_owned())?;
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.decorator = Some(decorator);
         state.me = current_user();
      });
      defer(Hook::Watch.into(), 0);
      Ok(())
   }

   fn render(_tag: Hook, id: u64) -> Option<Rendered> {
      let found = STATE.with_borrow_mut(|state| {
         if state.me == Some(id) {
            return None;
         }
         let guild = state.guild?;
         match state.facts.get(&(guild, id)) {
            Some(facts) => facts.clone(),
            None => {
               if state.queued.insert((guild, id)) {
                  state.pending.push((guild, id));
                  defer(Hook::Load.into(), id);
               }
               None
            },
         }
      })?;
      let piece = with_settings(|settings| pick(&found, settings))?;
      Some(Rendered {
         pieces: vec![piece],
         tint:   None,
      })
   }

   async fn deferred(tag: Hook, _id: u64) {
      match tag {
         Hook::Load => {
            let batch = STATE.with_borrow_mut(|state| std::mem::take(&mut state.pending));
            for (guild, user) in batch {
               let facts = load(guild, user).await;
               STATE.with_borrow_mut(|state| {
                  if state.facts.len() >= CACHE_LIMIT {
                     state.facts.clear();
                  }
                  state.facts.insert((guild, user), facts);
                  state.queued.remove(&(guild, user));
               });
               invalidate(Some(user));
            }
         },
         Hook::Watch => {
            if STATE.with_borrow_mut(|state| std::mem::replace(&mut state.watching, true)) {
               return;
            }
            loop {
               let guild = current_place().guild;
               let moved = STATE.with_borrow_mut(|state| {
                  if state.me.is_none() {
                     state.me = current_user();
                  }
                  let moved = state.guild != guild;
                  state.guild = guild;
                  moved
               });
               if moved {
                  invalidate(None);
               }
               place_moved(WATCH_MS).await;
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
            STATE.with_borrow_mut(|state| state.facts.retain(|(_, cached), _| *cached != user));
            invalidate(Some(user));
         },
         Hook::RoleUpdate => {
            let guild = payload.guild();
            STATE.with_borrow_mut(|state| state.facts.retain(|(cached, _), _| Some(*cached) != guild));
            invalidate(None);
         },
         _ => {},
      }
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      SETTINGS.set(Some(options.into()));
      invalidate(None);
   }
}
