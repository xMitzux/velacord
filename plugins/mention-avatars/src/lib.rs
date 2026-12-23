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
   ui::{
      Decorator,
      Glyph,
      GlyphArt,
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

const WATCH_MS: u32 = 500;
const CACHE_LIMIT: usize = 20_000;
const PICTURE_SIZE: u32 = 32;
const SETTLE_MS: u32 = 3000;
const MISSING_RETRY_MS: u64 = 10_000;
const BLANK: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1 1"/>"#;

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "serverAvatars",
      title = "Server avatars",
      description = "Use the avatar someone set for this server, if they have one",
      default = true
   )]
   server_avatars: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Mention,
   Load,
   Watch,
   UserUpdate,
   MemberUpdate,
   RoleUpdate,
   Roles,
   Server,
}

#[derive(Default)]
struct State {
   avatars:   HashMap<(u64, u64), String>,
   roles:     HashMap<u64, Option<String>>,
   missing:   HashMap<(u64, u64), u64>,
   loaded:    bool,
   pending:   Vec<(u64, u64)>,
   queued:    HashSet<(u64, u64)>,
   guild:     Option<u64>,
   watching:  bool,
   decorator: Option<Decorator>,
   hooks:     Vec<Subscription>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
   static SERVER_AVATARS: RefCell<Option<bool>> = const { RefCell::new(None) };
}

fn server_avatars() -> bool {
   SERVER_AVATARS.with_borrow_mut(|on| *on.get_or_insert_with(|| Options::load().server_avatars))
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

async fn field(table: &str, keys: Vec<String>, path: &str) -> Option<String> {
   let query = format!("SELECT json_extract(CAST(v AS TEXT), '{path}') FROM {table} WHERE k IN (?, ?) LIMIT 1");
   let rows = sql(query, keys).await.ok()?;
   text_of(rows.rows.first()?.first()).filter(|text| !text.is_empty())
}

fn user_picture(user: u64, hash: Option<&str>) -> String {
   match hash {
      Some(hash) => format!("https://cdn.discordapp.com/avatars/{user}/{hash}.png?size={PICTURE_SIZE}"),
      None => format!("https://cdn.discordapp.com/embed/avatars/{}.png", (user >> 22) % 6),
   }
}

async fn saved_avatar(user: u64) -> Option<Option<String>> {
   let query = "SELECT json_extract(CAST(v AS TEXT), '$.avatar') FROM users WHERE k IN (?, ?) LIMIT 1".to_owned();
   let rows = sql(query, vec![format!("{user:020}"), user.to_string()]).await.ok()?;
   let row = rows.rows.first()?;
   Some(text_of(row.first()).filter(|hash| !hash.is_empty()))
}

async fn load(guild: u64, user: u64) -> Option<String> {
   if guild != 0 && server_avatars() {
      let keys = vec![format!("{guild:020}:{user:020}"), format!("{guild}:{user}")];
      if let Some(hash) = field("members", keys, "$.avatar").await {
         return Some(format!(
            "https://cdn.discordapp.com/guilds/{guild}/users/{user}/avatars/{hash}.png?size={PICTURE_SIZE}"
         ));
      }
   }
   let hash = saved_avatar(user).await?;
   Some(user_picture(user, hash.as_deref()))
}

fn id_of(value: &Value) -> Option<u64> {
   value.unsigned().or_else(|| value.text()?.parse().ok())
}

fn role_icon(role: &Value) -> Option<(u64, Option<String>)> {
   let id = role.get("id").as_ref().and_then(id_of)?;
   let icon = role
      .get("icon")
      .and_then(|icon| icon.text())
      .filter(|icon| !icon.is_empty())
      .map(|icon| format!("https://cdn.discordapp.com/role-icons/{id}/{icon}.png?size={PICTURE_SIZE}"));
   Some((id, icon))
}

async fn all_roles() -> HashMap<u64, Option<String>> {
   let mut found = HashMap::new();
   let Ok(rows) = sql("SELECT CAST(v AS TEXT) FROM guilds".to_owned(), Vec::new()).await else {
      return found;
   };
   for row in &rows.rows {
      let Some(server) = text_of(row.first()).as_deref().and_then(Value::parse) else {
         continue;
      };
      if let Some(roles) = server.get("roles") {
         found.extend(roles.items().iter().filter_map(role_icon));
      }
   }
   found
}

async fn ensure_roles() {
   if STATE.with_borrow(|state| state.loaded) {
      return;
   }
   let roles = all_roles().await;
   STATE.with_borrow_mut(|state| {
      state.roles.extend(roles);
      state.missing.clear();
      state.loaded = true;
   });
}

fn picture(url: String) -> Rendered {
   Rendered {
      pieces: vec![Piece {
         text:  String::new(),
         color: None,
         icons: vec![Glyph {
            art:   GlyphArt::Svg(BLANK.to_owned()),
            color: None,
            uri:   Some(url),
         }],
      }],
      tint:   None,
   }
}

struct MentionAvatars;

#[velacord_sdk::plugin(
   min_velacord: "2026.12.23.1200",
   grants: [gateway],
   settings: Options,
   tags: Hook,
   description: "Shows user avatars and role icons inside mentions",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for MentionAvatars {
   async fn init() -> Result<(), String> {
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = Vec::new();
      for (hook, event) in [
         (Hook::UserUpdate, "USER_UPDATE"),
         (Hook::MemberUpdate, Event::GuildMemberUpdate.name()),
         (Hook::RoleUpdate, "GUILD_ROLE_UPDATE"),
         (Hook::RoleUpdate, "GUILD_ROLE_CREATE"),
         (Hook::Server, Event::GuildCreate.name()),
         (Hook::Server, Event::Ready.name()),
      ] {
         match subscribe(hook.into(), event, all) {
            Ok(subscription) => hooks.push(subscription),
            Err(err) => write(Level::Info, &format!("mention-avatars: {event} is not tracked: {err:?}")),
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
      let url = STATE.with_borrow_mut(|state| {
         if let Some(icon) = state.roles.get(&id) {
            return icon.clone();
         }
         let guild = state.guild.unwrap_or(0);
         match state.avatars.get(&(guild, id)) {
            Some(url) => Some(url.clone()),
            None => {
               let waiting = state
                  .missing
                  .get(&(guild, id))
                  .is_some_and(|since| now().saturating_sub(*since) < MISSING_RETRY_MS);
               if !waiting && state.queued.insert((guild, id)) {
                  state.pending.push((guild, id));
                  defer(Hook::Load.into(), id);
               }
               None
            },
         }
      })?;
      Some(picture(url))
   }

   async fn deferred(tag: Hook, wait: u64) {
      match tag {
         Hook::Load => {
            ensure_roles().await;
            let batch = STATE.with_borrow_mut(|state| std::mem::take(&mut state.pending));
            for (guild, user) in batch {
               if STATE.with_borrow_mut(|state| state.roles.contains_key(&user) && state.queued.remove(&(guild, user))) {
                  invalidate(Some(user));
                  continue;
               }
               let url = load(guild, user).await;
               let found = url.is_some();
               STATE.with_borrow_mut(|state| {
                  state.queued.remove(&(guild, user));
                  let Some(url) = url else {
                     state.missing.insert((guild, user), now());
                     return;
                  };
                  if state.avatars.len() >= CACHE_LIMIT {
                     state.avatars.clear();
                  }
                  state.missing.remove(&(guild, user));
                  state.avatars.insert((guild, user), url);
               });
               if found {
                  invalidate(Some(user));
               }
            }
         },
         Hook::Roles => {
            if wait > 0 {
               sleep(SETTLE_MS).await;
               STATE.with_borrow_mut(|state| state.loaded = false);
            }
            ensure_roles().await;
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
               place_moved(WATCH_MS).await;
            }
         },
         _ => {},
      }
   }

   async fn gateway_event(tag: Hook, payload: &Payload) {
      if tag == Hook::Server {
         defer(Hook::Roles.into(), 1);
         return;
      }
      let json = payload.json();
      if tag == Hook::RoleUpdate {
         if let Some((id, icon)) = json.get("role").as_ref().and_then(role_icon) {
            STATE.with_borrow_mut(|state| state.roles.insert(id, icon));
            invalidate(Some(id));
         }
         return;
      }
      let user = match tag {
         Hook::UserUpdate => json.get("id").as_ref().and_then(id_of),
         Hook::MemberUpdate => json.get("user").and_then(|user| user.get("id")).as_ref().and_then(id_of),
         _ => None,
      };
      let Some(user) = user else {
         return;
      };
      STATE.with_borrow_mut(|state| state.avatars.retain(|(_, cached), _| *cached != user));
      invalidate(Some(user));
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      SERVER_AVATARS.set(Some(options.server_avatars));
      STATE.with_borrow_mut(|state| state.avatars.clear());
      invalidate(None);
   }
}
