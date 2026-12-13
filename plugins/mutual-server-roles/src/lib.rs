use std::{
   cell::RefCell,
   collections::{
      HashMap,
      HashSet,
   },
};

use velacord::plugin::{
   host::{
      current_user,
      defer,
      now,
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
      add_profile_section,
   },
};

const FRESH_MS: u64 = 60_000;
const REMEMBERED: usize = 500;
const SHOWN_SERVERS: usize = 5;
const ROLES_PER_SERVER: usize = 3;
const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

struct Shared {
   server: String,
   roles:  Vec<String>,
   more:   usize,
   joined: Option<String>,
}

thread_local! {
   static SECTION: RefCell<Option<Decorator>> = const { RefCell::new(None) };
   static FOUND: RefCell<HashMap<u64, (Option<String>, u64)>> = RefCell::new(HashMap::new());
   static LOOKING: RefCell<HashSet<u64>> = RefCell::new(HashSet::new());
}

fn text_of(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Integer(number) => Some(number.to_string()),
      _ => None,
   }
}

fn id_of(value: &Value) -> Option<u64> {
   value.unsigned().or_else(|| value.text()?.parse().ok())
}

fn joined_on(iso: &str) -> Option<String> {
   let date = iso.get(..10)?;
   let mut parts = date.split('-');
   let year = parts.next()?;
   let month = parts.next()?.parse::<usize>().ok()?;
   let day = parts.next()?.parse::<u32>().ok()?;
   Some(format!("joined {day} {} {year}", MONTHS.get(month.checked_sub(1)?)?))
}

async fn guild(id: u64) -> Option<Value> {
   let rows = sql(
      "SELECT CAST(v AS TEXT) FROM guilds WHERE k = ? LIMIT 1".to_owned(),
      vec![format!("{id:020}")],
   )
   .await
   .ok()?;
   Value::parse(&text_of(rows.rows.first()?.first())?)
}

async fn shared(user: u64) -> Result<Vec<Shared>, String> {
   let rows = sql(
      "SELECT k, CAST(v AS TEXT) FROM members WHERE k LIKE ?".to_owned(),
      vec![format!("%:{user:020}")],
   )
   .await?;
   let mut found = Vec::new();
   for row in &rows.rows {
      let Some(guild_id) = text_of(row.first())
         .and_then(|key| key.split_once(':').and_then(|(guild, _)| guild.parse::<u64>().ok()))
      else {
         continue;
      };
      let Some(member) = text_of(row.get(1)).and_then(|text| Value::parse(&text)) else {
         continue;
      };
      let Some(server) = guild(guild_id).await else {
         continue;
      };
      let name = server
         .get("properties")
         .and_then(|properties| properties.get("name"))
         .or_else(|| server.get("name"))
         .and_then(|name| name.text())
         .unwrap_or_else(|| "A server".to_owned());
      let held = member
         .get("roles")
         .map(|roles| roles.items().iter().filter_map(id_of).collect::<HashSet<_>>())
         .unwrap_or_default();
      let mut roles = server
         .get("roles")
         .map(|roles| roles.items())
         .unwrap_or_default()
         .iter()
         .filter_map(|role| {
            let id = role.get("id").as_ref().and_then(id_of)?;
            if id == guild_id || !held.contains(&id) {
               return None;
            }
            let position = role.get("position").and_then(|position| position.integer()).unwrap_or(0);
            Some((position, role.get("name")?.text()?))
         })
         .collect::<Vec<_>>();
      roles.sort_by(|left, right| right.0.cmp(&left.0));
      let more = roles.len().saturating_sub(ROLES_PER_SERVER);
      found.push(Shared {
         server: name,
         roles: roles.into_iter().take(ROLES_PER_SERVER).map(|(_, name)| name).collect(),
         more,
         joined: member.get("joined_at").and_then(|joined| joined.text()).and_then(|iso| joined_on(&iso)),
      });
   }
   found.sort_by_key(|entry| entry.server.to_lowercase());
   Ok(found)
}

fn describe(entry: &Shared) -> String {
   let mut roles = if entry.roles.is_empty() { "no roles".to_owned() } else { entry.roles.join(", ") };
   if entry.more > 0 {
      roles.push_str(&format!(" and {} more", entry.more));
   }
   match &entry.joined {
      Some(joined) => format!("{}: {roles} ({joined})", entry.server),
      None => format!("{}: {roles}", entry.server),
   }
}

fn summary(found: &[Shared]) -> Option<String> {
   if found.is_empty() {
      return None;
   }
   let mut listed = found.iter().take(SHOWN_SERVERS).map(describe).collect::<Vec<_>>().join("  ·  ");
   let rest = found.len().saturating_sub(SHOWN_SERVERS);
   if rest > 0 {
      listed.push_str(&format!("  ·  and {rest} more servers"));
   }
   Some(listed)
}

struct MutualServerRoles;

#[velacord_sdk::plugin(
   grants: [gateway],
   description: "Shows someone's roles and join dates in the servers you share, on their profile",
   version: "1.0.0",
   author: "Velacord",
)]
impl Plugin for MutualServerRoles {
   async fn init() -> Result<(), String> {
      let section =
         add_profile_section(0, "Roles in shared servers", 0).map_err(|err| err.name().to_owned())?;
      SECTION.set(Some(section));
      Ok(())
   }

   fn render(_tag: u32, id: u64) -> Option<Rendered> {
      if current_user() == Some(id) {
         return None;
      }
      let known = FOUND.with_borrow(|found| found.get(&id).cloned());
      let stale = known.as_ref().is_none_or(|(_, at)| now().saturating_sub(*at) > FRESH_MS);
      if stale && LOOKING.with_borrow_mut(|looking| looking.insert(id)) {
         defer(0, id);
      }
      let text = known?.0?;
      Some(Rendered {
         pieces: vec![Piece {
            text,
            color: None,
            icons: Vec::new(),
         }],
         tint:   None,
      })
   }

   async fn deferred(_tag: u32, id: u64) {
      let text = match shared(id).await {
         Ok(found) => summary(&found),
         Err(err) => {
            write(Level::Warn, &format!("mutual-server-roles: {err}"));
            None
         },
      };
      FOUND.with_borrow_mut(|found| {
         if found.len() >= REMEMBERED {
            found.clear();
         }
         found.insert(id, (text, now()));
      });
      LOOKING.with_borrow_mut(|looking| looking.remove(&id));
      SECTION.with_borrow(|section| {
         if let Some(section) = section {
            section.invalidate(Some(id));
         }
      });
   }
}
