use std::collections::{
   HashMap,
   HashSet,
};

use velacord_sdk::{
   Tree,
   app,
   events,
   events::{
      Event,
      Heard,
   },
   marks,
   marks::{
      Drawing,
      Marker,
      Piece,
      Place,
   },
   past,
   screen,
};

const BESIDE_ROLE_ICON: i32 = 100;
const WATCH_MS: u32 = 500;
const CACHE_LIMIT: usize = 20_000;
const PLAIN_COLOR: u32 = 0xFF94_9BA4;
const OPAQUE: u32 = 0xFF00_0000;

velacord_sdk::options! {
   role_colors = switch(on),
      "In the colors of the roles",
      "Show the role name in the role's own color";

   skip_bots = switch(off),
      "Skip bots",
      "Don't show roles for bot accounts";

   skip_roles = line,
      "Roles to skip (role IDs)",
      "Role IDs separated by commas. The next highest role shows in their place";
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
   decorator: Option<Marker>,
   watching:  bool,
}

velacord_sdk::memory! {
   STATE: State;
   SETTINGS: Option<Cached>;
}

fn with_settings<T>(read: impl FnOnce(&Cached) -> T) -> T {
   SETTINGS.with_borrow_mut(|cached| read(cached.get_or_insert_with(|| Options::load().into())))
}

fn invalidate(user: Option<u64>) {
   STATE.with_borrow(|state| {
      if let Some(decorator) = &state.decorator {
         decorator.refresh(user);
      }
   });
}

async fn row(table: &str, key: String) -> Option<Tree> {
   let rows = past::ask(
      format!("SELECT CAST(v AS TEXT) FROM {table} WHERE k = ? LIMIT 1"),
      vec![key],
   )
   .await
   .ok()?;
   rows.rows.first()?.tree(0)
}

fn color_of_role(role: &Tree) -> u32 {
   let direct = role.id("color");
   let nested = role.id("colors/primary_color");
   direct
      .filter(|color| *color != 0)
      .or(nested)
      .and_then(|color| u32::try_from(color).ok())
      .unwrap_or(0)
}

async fn load(guild: u64, user: u64) -> Option<Facts> {
   let member = row("members", format!("{guild:020}:{user:020}")).await?;
   let held = member
      .at("roles")
      .map(|roles| {
         roles
            .items()
            .iter()
            .filter_map(Tree::as_id)
            .collect::<HashSet<_>>()
      })
      .unwrap_or_default();
   let bot = row("users", format!("{user:020}"))
      .await
      .and_then(|account| account.truth("bot"))
      .unwrap_or(false);
   if held.is_empty() {
      return Some(Facts {
         bot,
         roles: Vec::new(),
      });
   }
   let server = row("guilds", format!("{guild:020}")).await?;
   let mut roles = server
      .list("roles")
      .iter()
      .filter_map(|role| {
         let id = role.id("id")?;
         if id == guild || !held.contains(&id) {
            return None;
         }
         let position = role.whole("position").unwrap_or(0);
         let name = role.text("name")?;
         Some((position, Role {
            id,
            name,
            color: color_of_role(role),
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
   let role = facts
      .roles
      .iter()
      .find(|role| !settings.skip_roles.contains(&role.id))?;
   let color = if settings.role_colors && role.color != 0 {
      OPAQUE | role.color
   } else {
      PLAIN_COLOR
   };
   Some(Piece::words(role.name.clone()).tinted(color))
}

struct ShowRolesInChat;

#[velacord_sdk::plugin(
   options: Options,
   tags: Hook,
   description: "Shows each person's highest role next to their name in server chats",
   version: "1.0.3",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for ShowRolesInChat {
   async fn start() -> Result<(), String> {
      events::watch([
         (Hook::MemberUpdate, Event::GuildMemberUpdate.name()),
         (Hook::RoleUpdate, "GUILD_ROLE_UPDATE"),
      ]);
      let decorator = marks::add(Hook::Author, Place::AuthorRole, BESIDE_ROLE_ICON)
         .or_else(|_| marks::add(Hook::Author, Place::AuthorName, BESIDE_ROLE_ICON))
         .map_err(|err| err.name().to_owned())?;
      STATE.with_borrow_mut(|state| {
         state.decorator = Some(decorator);
         state.me = app::me();
      });
      app::later(Hook::Watch, 0);
      Ok(())
   }

   fn draw(_tag: Hook, id: u64) -> Option<Drawing> {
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
                  app::later(Hook::Load, id);
               }
               None
            },
         }
      })?;
      let piece = with_settings(|settings| pick(&found, settings))?;
      Some(Drawing::row([piece]))
   }

   async fn later(tag: Hook, _id: u64) {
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
               let guild = screen::here().guild;
               let moved = STATE.with_borrow_mut(|state| {
                  if state.me.is_none() {
                     state.me = app::me();
                  }
                  let moved = state.guild != guild;
                  state.guild = guild;
                  moved
               });
               if moved {
                  invalidate(None);
               }
               screen::moved(WATCH_MS).await;
            }
         },
         _ => {},
      }
   }

   async fn heard(tag: Hook, payload: &Heard) {
      match tag {
         Hook::MemberUpdate => {
            let json = payload;
            let Some(user) = json
               .at("user")
               .and_then(|user| user.at("id"))
               .as_ref()
               .and_then(Tree::as_id)
            else {
               return;
            };
            STATE.with_borrow_mut(|state| state.facts.retain(|(_, cached), _| *cached != user));
            invalidate(Some(user));
         },
         Hook::RoleUpdate => {
            let guild = payload.guild();
            STATE.with_borrow_mut(|state| {
               state.facts.retain(|(cached, _), _| Some(*cached) != guild)
            });
            invalidate(None);
         },
         _ => {},
      }
   }

   async fn changed(_key: OptionsKey, options: Options) {
      SETTINGS.set(Some(options.into()));
      invalidate(None);
   }
}
