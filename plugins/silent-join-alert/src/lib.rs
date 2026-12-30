use std::collections::HashSet;

use velacord_sdk::{
   Tree,
   app,
   clock,
   events,
   events::{
      Event,
      Heard,
   },
   past,
   rest,
   rest::{
      Method,
      Request,
      Route,
      Target,
   },
   screen,
   screen::Note,
   stay,
};

const OWN_JOIN_MS: u64 = 120_000;
const JOINED_LATELY: u64 = 15 * 60_000;
const CALM_DOWN: u32 = 5_000;
const KNOWN_LIMIT: usize = 2_000;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Load,
   GuildCreate,
   GuildDelete,
   Invite,
   Member,
   Create,
   Check,
}

#[derive(Default)]
struct State {
   me:      Option<u64>,
   loaded:  bool,
   known:   HashSet<u64>,
   pending: Vec<String>,
}

velacord_sdk::memory! {
   STATE: State;
   LAST_JOIN: Cell<u64>;
}

fn field(guild: &Tree, key: &str) -> Option<Tree> {
   guild
      .at("properties")
      .and_then(|properties| properties.field(key))
      .or_else(|| guild.field(key))
}

async fn learn_known() {
   match past::ask("SELECT k FROM guilds", Vec::new()).await {
      Ok(servers) => {
         STATE.with_borrow_mut(|state| {
            state
               .known
               .extend(servers.rows.iter().filter_map(|row| row.id(0)));
            state.loaded = true;
         });
      },
      Err(err) => app::warn(&format!("servers can't be read: {err}")),
   }
}

fn joined_here_recently(at: u64) -> bool {
   let last = LAST_JOIN.get();
   last != 0 && at.saturating_sub(last) <= OWN_JOIN_MS
}

fn is_join(tag: Hook, path: &str) -> bool {
   let path = path.split('?').next().unwrap_or(path);
   match tag {
      Hook::Invite => true,
      Hook::Member => path.ends_with("/members/@me"),
      Hook::Create => {
         path == "/guilds"
            || path.starts_with("/guilds/templates/")
            || (path.starts_with("/guilds/") && path.ends_with("/join"))
      },
      _ => false,
   }
}

async fn check() {
   app::sleep(CALM_DOWN).await;
   let found = STATE.with_borrow_mut(|state| std::mem::take(&mut state.pending));
   if found.is_empty() || joined_here_recently(app::clock()) {
      return;
   }
   for name in found {
      screen::notify(
         &Note::new(
            &format!("You were added to {name}"),
            "You joined this server, but not from this device in the last two minutes. If you did \
             not join it on another device, an app with access to your account may have added you. \
             Check Authorized Apps in Settings.",
         )
         .stay(),
      );
   }
}

fn route(method: Method, prefix: &str, suffix: Option<&str>) -> Route {
   Route::to(Target::under(prefix, suffix)).only(method)
}

struct SilentJoinAlert;

#[velacord_sdk::plugin(
   tags: Hook,
   description: "Warns you when you show up in a new server that you did not join from this device",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for SilentJoinAlert {
   async fn start() -> Result<(), String> {
      events::watch([
         (Hook::GuildCreate, Event::GuildCreate),
         (Hook::GuildDelete, Event::GuildDelete),
      ]);
      stay(rest::follow(
         Hook::Invite,
         &route(Method::Post, "/invites/", None),
      ));
      stay(rest::follow(
         Hook::Member,
         &route(Method::Put, "/guilds/", Some("/members/@me")),
      ));
      stay(rest::follow(
         Hook::Create,
         &route(Method::Post, "/guilds", None),
      ));
      STATE.with_borrow_mut(|state| {
         state.me = app::me();
      });
      app::later(Hook::Load, 0);
      Ok(())
   }

   async fn later(tag: Hook, _id: u64) {
      if tag == Hook::Load {
         learn_known().await;
      } else {
         check().await;
      }
   }

   async fn answered(tag: Hook, request: Request, _status: u16, _body: &Tree) {
      if is_join(tag, &request.path) {
         LAST_JOIN.set(app::clock());
      }
   }

   async fn heard(tag: Hook, payload: &Heard) {
      let json = payload;
      let Some(guild) = json.id("id").or_else(|| payload.guild()) else {
         return;
      };
      match tag {
         Hook::GuildCreate => {
            let flag = |key: &str| json.field(key).and_then(|value| value.as_truth()) == Some(true);
            if flag("unavailable") || flag("lurker") {
               return;
            }
            let (loaded, fresh, me) = STATE.with_borrow_mut(|state| {
               let fresh = state.known.len() < KNOWN_LIMIT && state.known.insert(guild);
               (state.loaded, fresh, state.me)
            });
            if !loaded || !fresh {
               return;
            }
            let owner = field(&json, "owner_id").as_ref().and_then(Tree::as_id);
            if owner.is_some() && owner == me {
               return;
            }
            let at = app::clock();
            let recent = json
               .text("joined_at")
               .and_then(|joined| clock::read(&joined))
               .is_some_and(|joined| at.abs_diff(joined) <= JOINED_LATELY);
            if !recent {
               return;
            }
            let name = field(&json, "name")
               .and_then(|name| name.as_text())
               .filter(|name| !name.trim().is_empty())
               .unwrap_or_else(|| "a new server".to_owned());
            STATE.with_borrow_mut(|state| state.pending.push(name));
            app::later(Hook::Check, guild);
         },
         Hook::GuildDelete => {
            if json.truth("unavailable") == Some(true) {
               return;
            }
            STATE.with_borrow_mut(|state| state.known.remove(&guild));
         },
         _ => {},
      }
   }
}
