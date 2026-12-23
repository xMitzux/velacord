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
const OPAQUE: u32 = 0xFF00_0000;
const SETTLE_MS: u32 = 3000;
const MISSING_RETRY_MS: u64 = 10_000;

const VOICE_STATE: &str = "VOICE_STATE_UPDATE";
const MEMBER_LIST: &str = "GUILD_MEMBER_LIST_UPDATE";
const MEMBERS_CHUNK: &str = "GUILD_MEMBERS_CHUNK";

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "chatMentions",
      title = "Voice channels and mentions",
      description = "Show role colors in voice channels and on mentions in chat. A mention you are still typing keeps its normal color",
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
   Member,
   Members,
   MemberList,
   Voice,
   RoleSaved,
   RoleDelete,
   Server,
   Ready,
   Roles,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Role {
   guild:    u64,
   position: i64,
   color:    u32,
   extra:    Vec<u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Found {
   color: Option<u32>,
   extra: Vec<u32>,
}

#[derive(Default)]
struct State {
   colors:    HashMap<(u64, u64), Found>,
   held:      HashMap<(u64, u64), Vec<u64>>,
   missing:   HashMap<(u64, u64), u64>,
   roles:     HashMap<u64, Role>,
   changed:   HashSet<u64>,
   pending:   Vec<(u64, u64)>,
   queued:    HashSet<(u64, u64)>,
   guild:     Option<u64>,
   watching:  bool,
   decorator: Option<Decorator>,
   hooks:     Vec<Subscription>,
}

impl State {
   fn color_of(&self, guild: u64, held: &[u64]) -> Found {
      held
         .iter()
         .filter(|id| **id != guild)
         .filter_map(|id| Some((id, self.roles.get(id)?)))
         .filter(|(_, role)| role.guild == guild && role.color != 0)
         .max_by(|left, right| left.1.position.cmp(&right.1.position).then(right.0.cmp(left.0)))
         .map(|(_, role)| {
            Found {
               color: Some(role.color),
               extra: role.extra.clone(),
            }
         })
         .unwrap_or_default()
   }

   fn learn(&mut self, guild: u64, user: u64, held: Vec<u64>) -> bool {
      let at = (guild, user);
      let before = self.colors.get(&at).cloned();
      if before.is_some() && self.held.get(&at) == Some(&held) {
         return false;
      }
      if self.held.len() >= CACHE_LIMIT {
         self.held.clear();
         self.colors.clear();
      }
      self.missing.remove(&at);
      let found = self.color_of(guild, &held);
      self.held.insert(at, held);
      let changed = before.as_ref() != Some(&found);
      self.colors.insert(at, found);
      changed
   }

   fn recolor(&mut self, guild: u64) -> Vec<u64> {
      let mut changed = Vec::new();
      let members = self
         .held
         .iter()
         .filter(|((server, _), _)| *server == guild)
         .map(|(at, held)| (*at, self.color_of(guild, held)))
         .collect::<Vec<_>>();
      for (at, found) in members {
         if self.colors.get(&at) != Some(&found) {
            self.colors.insert(at, found);
            changed.push(at.1);
         }
      }
      changed
   }

   fn save_role(&mut self, id: u64, role: Role) -> Vec<u64> {
      self.changed.insert(id);
      let guild = role.guild;
      if self.roles.get(&id) == Some(&role) {
         return Vec::new();
      }
      self.roles.insert(id, role);
      let mut changed = self.recolor(guild);
      changed.push(id);
      changed
   }

   fn drop_role(&mut self, id: u64) -> Vec<u64> {
      self.changed.insert(id);
      let Some(role) = self.roles.remove(&id) else {
         return Vec::new();
      };
      let mut changed = self.recolor(role.guild);
      changed.push(id);
      changed
   }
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

fn parse_role(guild: u64, role: &Value) -> Option<(u64, Role)> {
   let id = role.get("id").as_ref().and_then(id_of)?;
   Some((id, Role {
      guild,
      position: role.get("position").and_then(|position| position.integer()).unwrap_or(0),
      color: role_color(role),
      extra: role_extra(role),
   }))
}

fn held_roles(member: &Value) -> Option<Vec<u64>> {
   Some(member.get("roles")?.items().iter().filter_map(id_of).collect())
}

fn user_of(member: &Value) -> Option<u64> {
   id_of(&member.get("user")?.get("id")?)
}

fn guild_of(json: &Value) -> Option<u64> {
   id_of(&json.get("guild_id")?)
}

async fn all_roles() -> Option<HashMap<u64, Role>> {
   let rows = sql("SELECT k, CAST(v AS TEXT) FROM guilds".to_owned(), Vec::new()).await.ok()?;
   let mut found = HashMap::new();
   for row in &rows.rows {
      let Some(guild) = text_of(row.first()).and_then(|key| key.trim().parse::<u64>().ok()) else {
         continue;
      };
      let Some(server) = text_of(row.get(1)).as_deref().and_then(Value::parse) else {
         continue;
      };
      let Some(roles) = server.get("roles") else {
         continue;
      };
      found.extend(roles.items().iter().filter_map(|role| parse_role(guild, role)));
   }
   Some(found)
}

async fn load(guild: u64, user: u64) -> bool {
   let member = row("members", format!("{guild:020}:{user:020}")).await;
   let saved = member.as_ref().and_then(held_roles);
   STATE.with_borrow_mut(|state| {
      let at = (guild, user);
      state.queued.remove(&at);
      match state.held.get(&at).cloned().or(saved) {
         Some(held) => state.learn(guild, user, held),
         None => {
            state.missing.insert(at, now());
            false
         },
      }
   })
}

fn learn_members(guild: u64, members: &[Value]) {
   let changed = STATE.with_borrow_mut(|state| {
      members
         .iter()
         .filter_map(|member| {
            let user = user_of(member)?;
            state.learn(guild, user, held_roles(member)?).then_some(user)
         })
         .collect::<Vec<_>>()
   });
   for user in changed {
      invalidate(Some(user));
   }
}

fn listed_members(json: &Value) -> Vec<Value> {
   let mut members = Vec::new();
   for op in json.get("ops").map(|ops| ops.items()).unwrap_or_default() {
      let many = op.get("items").map(|items| items.items()).unwrap_or_default();
      members.extend(many.iter().chain(op.get("item").as_ref()).filter_map(|item| item.get("member")));
   }
   members
}

struct RoleColorEverywhere;

#[velacord_sdk::plugin(
   min_velacord: "2026.12.23.1200",
   grants: [gateway],
   settings: Options,
   tags: Hook,
   description: "Shows role colors for people in voice channels, on mentions in chat and on role headers in the member list (Windows and Linux)",
   version: "1.0.6",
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
         (Hook::Member, Event::GuildMemberUpdate.name()),
         (Hook::Member, "GUILD_MEMBER_ADD"),
         (Hook::Members, MEMBERS_CHUNK),
         (Hook::MemberList, MEMBER_LIST),
         (Hook::Voice, VOICE_STATE),
         (Hook::RoleSaved, "GUILD_ROLE_CREATE"),
         (Hook::RoleSaved, "GUILD_ROLE_UPDATE"),
         (Hook::RoleDelete, "GUILD_ROLE_DELETE"),
         (Hook::Server, Event::GuildCreate.name()),
         (Hook::Ready, Event::Ready.name()),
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
         if let Some(role) = state.roles.get(&id) {
            return (groups && role.color != 0).then_some((role.color, Vec::new()));
         }
         if !mentions {
            return None;
         }
         let at = (state.guild?, id);
         if let Some(found) = state.colors.get(&at) {
            return found.color.map(|color| (color, found.extra.clone()));
         }
         if state.missing.get(&at).is_some_and(|since| now().saturating_sub(*since) < MISSING_RETRY_MS) {
            return None;
         }
         if state.queued.insert(at) {
            state.pending.push(at);
            defer(Hook::Load.into(), id);
         }
         None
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

   async fn deferred(tag: Hook, wait: u64) {
      match tag {
         Hook::Load => {
            let batch = STATE.with_borrow_mut(|state| std::mem::take(&mut state.pending));
            for (guild, user) in batch {
               if load(guild, user).await {
                  invalidate(Some(user));
               }
            }
         },
         Hook::Roles => {
            if wait > 0 {
               sleep(SETTLE_MS).await;
            }
            let Some(saved) = all_roles().await else {
               write(Level::Warn, "role-color-everywhere: reading the roles failed");
               return;
            };
            STATE.with_borrow_mut(|state| {
               let mut roles = saved;
               roles.retain(|id, _| !state.changed.contains(id));
               for id in &state.changed {
                  if let Some(role) = state.roles.remove(id) {
                     roles.insert(*id, role);
                  }
               }
               state.roles = roles;
               state.colors.clear();
               state.missing.clear();
               let held = std::mem::take(&mut state.held);
               for ((guild, user), roles) in held {
                  state.learn(guild, user, roles);
               }
            });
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
      let json = payload.json();
      let changed = match tag {
         Hook::Member => {
            if let Some(guild) = guild_of(&json) {
               learn_members(guild, &[json]);
            }
            return;
         },
         Hook::Members => {
            if let Some(guild) = guild_of(&json) {
               learn_members(guild, &json.get("members").map(|list| list.items()).unwrap_or_default());
            }
            return;
         },
         Hook::MemberList => {
            if let Some(guild) = guild_of(&json) {
               learn_members(guild, &listed_members(&json));
            }
            return;
         },
         Hook::Voice => {
            if let (Some(guild), Some(member)) = (guild_of(&json), json.get("member")) {
               learn_members(guild, &[member]);
            }
            return;
         },
         Hook::RoleSaved => {
            let role = guild_of(&json).and_then(|guild| parse_role(guild, &json.get("role")?));
            let Some((id, role)) = role else {
               return;
            };
            STATE.with_borrow_mut(|state| state.save_role(id, role))
         },
         Hook::RoleDelete => {
            let Some(id) = json.get("role_id").as_ref().and_then(id_of) else {
               return;
            };
            STATE.with_borrow_mut(|state| state.drop_role(id))
         },
         Hook::Server => {
            let Some(guild) = json.get("id").as_ref().and_then(id_of) else {
               return;
            };
            if !STATE.with_borrow(|state| state.roles.values().any(|role| role.guild == guild)) {
               defer(Hook::Roles.into(), 1);
            }
            return;
         },
         Hook::Ready => {
            STATE.with_borrow_mut(|state| {
               state.held.clear();
               state.changed.clear();
            });
            defer(Hook::Roles.into(), 1);
            return;
         },
         _ => return,
      };
      for id in changed {
         invalidate(Some(id));
      }
   }

   async fn account_switched(_user: u64) {
      defer(Hook::Roles.into(), 0);
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      SWITCHES.set(Some((options.chat_mentions, options.member_list)));
      invalidate(None);
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   fn role(position: i64, color: u32) -> Role {
      Role {
         guild: 1,
         position,
         color,
         extra: Vec::new(),
      }
   }

   fn state() -> State {
      let mut state = State::default();
      state.roles.insert(10, role(1, 0xFF0000));
      state.roles.insert(11, role(2, 0x00FF00));
      state.roles.insert(12, role(3, 0));
      state
   }

   fn color(state: &State, user: u64) -> Option<u32> {
      state.colors.get(&(1, user))?.color
   }

   #[test]
   fn taking_a_role_away_shows_the_next_color() {
      let mut state = state();
      assert!(state.learn(1, 7, vec![10, 11, 12]));
      assert_eq!(color(&state, 7), Some(0x00FF00));
      assert!(state.learn(1, 7, vec![10]));
      assert_eq!(color(&state, 7), Some(0xFF0000));
      assert!(state.learn(1, 7, Vec::new()));
      assert_eq!(color(&state, 7), None);
      assert!(!state.learn(1, 7, Vec::new()));
   }

   #[test]
   fn deleting_or_changing_a_role_recolors_everyone_who_has_it() {
      let mut state = state();
      state.learn(1, 7, vec![10, 11]);
      state.learn(1, 8, vec![10]);
      assert_eq!(state.drop_role(11), vec![7, 11]);
      assert_eq!(color(&state, 7), Some(0xFF0000));
      let mut changed = state.save_role(10, role(1, 0x0000FF));
      changed.sort_unstable();
      assert_eq!(changed, vec![7, 8, 10]);
      assert_eq!(color(&state, 8), Some(0x0000FF));
      assert!(state.save_role(10, role(1, 0x0000FF)).is_empty());
   }

   #[test]
   fn roles_of_another_server_never_count() {
      let mut state = state();
      state.learn(2, 7, vec![10, 11]);
      assert_eq!(state.colors[&(2, 7)].color, None);
   }
}
