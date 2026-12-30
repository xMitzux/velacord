use std::{
   collections::HashMap,
   path::PathBuf,
   sync::{
      LazyLock,
      Mutex,
   },
   time::{
      Duration,
      Instant,
   },
};

use phoenix_hook::image::Image;
use phoenix_runtime::store;
use phoenix_sigs::locate::chat;

use crate::{
   detour::{
      Original,
      guarded,
   },
   known_message::{
      self,
      Origin,
   },
   located::{
      self,
      LazyMap,
      OrWarn,
   },
   switches::{
      Flag,
      locked,
   },
};

type StartCall = unsafe extern "C" fn(*const u8, u64, u32, u32);

const LOW_BYTE: u32 = 0xFF;
const MOST_KNOWN: usize = 1024;
const ROLES_FRESH: Duration = Duration::from_secs(60);

static START: Original<StartCall> = Original::new();
static LISTS: Flag = Flag::off();
static RULES: Mutex<Rules> = Mutex::new(Rules::OFF);
static GUILDS: LazyLock<Mutex<HashMap<u64, Option<u64>>>> =
   LazyLock::new(|| Mutex::new(HashMap::new()));
static ROLES: LazyLock<Mutex<HashMap<(u64, u64), (Vec<u64>, Instant)>>> =
   LazyLock::new(|| Mutex::new(HashMap::new()));

#[derive(Clone)]
pub struct Rules {
   pub on:              bool,
   pub shift_pings:     bool,
   pub everyone_except: bool,
   pub users:           Vec<u64>,
   pub roles:           Vec<u64>,
}

impl Rules {
   pub const OFF: Self = Self {
      on:              false,
      shift_pings:     false,
      everyone_except: false,
      users:           Vec::new(),
      roles:           Vec::new(),
   };

   fn has_lists(&self) -> bool {
      self.on && !(self.users.is_empty() && self.roles.is_empty())
   }

   fn listed(&self, message: u64) -> bool {
      if self.users.is_empty() && self.roles.is_empty() {
         return false;
      }
      let Some(origin) = origin(message) else {
         return false;
      };
      if self.users.contains(&origin.author) {
         return true;
      }
      !self.roles.is_empty()
         && member_roles(&origin)
            .iter()
            .any(|role| self.roles.contains(role))
   }

   fn mention(&self, message: u64, shift: bool) -> bool {
      let listed = self.listed(message);
      let exempt = if self.everyone_except {
         !listed
      } else {
         listed
      };
      if self.shift_pings {
         shift != exempt
      } else {
         !shift && exempt
      }
   }
}

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
   let at = located::get("chat::reply_start", || chat::reply_start(ix)).or_warn("reply ping", "");
   if let Some(at) = at
      && unsafe { START.at_entry(image, at, start, "reply start") }
   {
      log::info!("reply ping: hooked reply start @ {at:#x}");
   }
}

pub fn ready() -> bool {
   START.is_hooked()
}

pub fn wants_rows() -> bool {
   LISTS.is_on()
}

pub fn set(rules: Rules) {
   LISTS.turn(rules.has_lists());
   *locked(&RULES) = rules;
}

fn database() -> Option<PathBuf> {
   let files = phoenix_runtime::state()?.folder_for_files();
   let user = phoenix_runtime::account::person_signed_in()?;
   let path = files
      .join("store")
      .join(user.to_string())
      .join("cache.sqlite");
   path.is_file().then_some(path)
}

fn origin(message: u64) -> Option<Origin> {
   if let Some(origin) = known_message::on_screen(message) {
      return Some(origin);
   }
   let channel = crate::composer::input::channel_on_screen()?;
   let rows = store::query(&database()?, "SELECT v FROM messages WHERE k = ?", &[
      format!("{channel:020}:{message:020}"),
   ])
   .ok()?;
   known_message::origin_in(rows.first("v")?.text()?)
}

fn remember<K: Eq + std::hash::Hash, V>(map: &mut HashMap<K, V>, key: K, value: V) {
   if map.len() >= MOST_KNOWN {
      map.clear();
   }
   map.insert(key, value);
}

fn server_behind(origin: &Origin) -> Option<u64> {
   let mut known = locked(&GUILDS);
   if let Some(guild) = origin.guild {
      remember(&mut known, origin.channel, Some(guild));
      return Some(guild);
   }
   if let Some(&guild) = known.get(&origin.channel) {
      return guild;
   }
   drop(known);
   let database = database()?;
   let guild = store::query(
      &database,
      "SELECT k FROM channels WHERE k LIKE ? LIMIT 1",
      &[format!("%:{:020}", origin.channel)],
   )
   .ok()?
   .first("k")
   .and_then(|cell| cell.text())
   .and_then(|key| key.split(':').next()?.parse::<u64>().ok())
   .filter(|&guild| guild != 0);
   remember(&mut locked(&GUILDS), origin.channel, guild);
   guild
}

fn member_roles(origin: &Origin) -> Vec<u64> {
   let Some(guild) = server_behind(origin) else {
      return Vec::new();
   };
   let key = (guild, origin.author);
   if let Some((roles, at)) = locked(&ROLES).get(&key)
      && at.elapsed() < ROLES_FRESH
   {
      return roles.clone();
   }
   let Some(database) = database() else {
      return Vec::new();
   };
   let Some(roles) = store::query(
      &database,
      "SELECT json_extract(CAST(v AS TEXT), '$.roles') AS roles FROM members WHERE k = ?",
      &[format!("{guild:020}:{:020}", origin.author)],
   )
   .ok()
   .and_then(|rows| {
      let text = rows.first("roles")?.text()?.to_owned();
      serde_json::from_str::<Vec<String>>(&text).ok()
   }) else {
      return Vec::new();
   };
   let roles = roles
      .iter()
      .filter_map(|role| role.parse::<u64>().ok())
      .collect::<Vec<_>>();
   remember(&mut locked(&ROLES), key, (roles.clone(), Instant::now()));
   roles
}

unsafe extern "C" fn start(pane: *const u8, message: u64, mention: u32, toggle: u32) {
   let is_shown = toggle & LOW_BYTE != 0;
   let wanted = guarded(|| {
      let rules = is_shown
         .then(|| locked(&RULES).clone())
         .filter(|rules| rules.on)?;
      Some(rules.mention(message, mention & LOW_BYTE == 0))
   });
   let mention = wanted
      .flatten()
      .map_or(mention, |wanted| mention & !LOW_BYTE | u32::from(wanted));
   unsafe { START.function()(pane, message, mention, toggle) }
}

#[cfg(test)]
mod tests {
   use super::Rules;

   const MESSAGE: u64 = 1;

   fn rules(shift_pings: bool, everyone_except: bool) -> Rules {
      Rules {
         on: true,
         shift_pings,
         everyone_except,
         ..Rules::OFF
      }
   }

   #[test]
   fn shift_flips_the_ping_when_shift_pings() {
      let only_listed = rules(true, false);
      assert!(!only_listed.mention(MESSAGE, false));
      assert!(only_listed.mention(MESSAGE, true));
      let everyone_else = rules(true, true);
      assert!(everyone_else.mention(MESSAGE, false));
      assert!(!everyone_else.mention(MESSAGE, true));
   }

   #[test]
   fn shift_skips_the_ping_otherwise() {
      let only_listed = rules(false, false);
      assert!(!only_listed.mention(MESSAGE, false));
      assert!(!only_listed.mention(MESSAGE, true));
      let everyone_else = rules(false, true);
      assert!(everyone_else.mention(MESSAGE, false));
      assert!(!everyone_else.mention(MESSAGE, true));
   }
}
