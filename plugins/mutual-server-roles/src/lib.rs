use std::collections::{
   HashMap,
   HashSet,
};

use velacord_sdk::{
   Tree,
   app,
   clock,
   clock::Moment,
   marks,
   marks::{
      Drawing,
      Marker,
   },
   past,
};

const FRESH_FOR: u64 = 60_000;
const REMEMBERED: usize = 500;
const SHOWN_SERVERS: usize = 5;
const ROLES_PER_SERVER: usize = 3;
struct Shared {
   server: String,
   roles:  Vec<String>,
   more:   usize,
   joined: Option<String>,
}

velacord_sdk::memory! {
   SECTION: Option<Marker>;
   FOUND: HashMap<u64, (Option<String>, u64)>;
   LOOKING: HashSet<u64>;
}

fn joined_on(iso: &str) -> Option<String> {
   let joined = Moment::utc(clock::read(iso)?).date();
   Some(format!("joined {}", joined.short()))
}

async fn guild(id: u64) -> Option<Tree> {
   let query = "SELECT CAST(v AS TEXT) FROM guilds WHERE k = ? LIMIT 1";
   past::first(query, vec![format!("{id:020}")]).await.tree(0)
}

async fn shared(user: u64) -> Result<Vec<Shared>, String> {
   let rows = past::ask(
      "SELECT k, CAST(v AS TEXT) FROM members WHERE k LIKE ?".to_owned(),
      vec![format!("%:{user:020}")],
   )
   .await?;
   let mut found = Vec::new();
   for row in &rows.rows {
      let Some(guild_id) = row.any_text(0).and_then(|key| {
         key.split_once(':')
            .and_then(|(guild, _)| guild.parse::<u64>().ok())
      }) else {
         continue;
      };
      let Some(member) = row.tree(1) else {
         continue;
      };
      let Some(server) = guild(guild_id).await else {
         continue;
      };
      let name = server
         .at("properties")
         .and_then(|properties| properties.at("name"))
         .or_else(|| server.at("name"))
         .and_then(|name| name.as_text())
         .unwrap_or_else(|| "A server".to_owned());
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
      let mut roles = server
         .list("roles")
         .iter()
         .filter_map(|role| {
            let id = role.id("id")?;
            if id == guild_id || !held.contains(&id) {
               return None;
            }
            let position = role.whole("position").unwrap_or(0);
            Some((position, role.text("name")?))
         })
         .collect::<Vec<_>>();
      roles.sort_by(|left, right| right.0.cmp(&left.0));
      let more = roles.len().saturating_sub(ROLES_PER_SERVER);
      found.push(Shared {
         server: name,
         roles: roles
            .into_iter()
            .take(ROLES_PER_SERVER)
            .map(|(_, name)| name)
            .collect(),
         more,
         joined: member.text("joined_at").and_then(|iso| joined_on(&iso)),
      });
   }
   found.sort_by_key(|entry| entry.server.to_lowercase());
   Ok(found)
}

fn describe(entry: &Shared) -> String {
   let mut roles = if entry.roles.is_empty() {
      "no roles".to_owned()
   } else {
      entry.roles.join(", ")
   };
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
   let mut listed = found
      .iter()
      .take(SHOWN_SERVERS)
      .map(describe)
      .collect::<Vec<_>>()
      .join("  ·  ");
   let rest = found.len().saturating_sub(SHOWN_SERVERS);
   if rest > 0 {
      listed.push_str(&format!("  ·  plus {rest} other servers"));
   }
   Some(listed)
}

struct MutualServerRoles;

#[velacord_sdk::plugin(
   description: "Shows someone's roles and join dates in the servers you share, on their profile",
   version: "1.0.0",
   author: "Velacord",
)]
impl Plugin for MutualServerRoles {
   async fn start() -> Result<(), String> {
      let section = marks::add_section(0u32, "Roles in shared servers", 0)
         .map_err(|err| err.name().to_owned())?;
      SECTION.set(Some(section));
      Ok(())
   }

   fn draw(_tag: u32, id: u64) -> Option<Drawing> {
      if app::me() == Some(id) {
         return None;
      }
      let known = FOUND.with_borrow(|found| found.get(&id).cloned());
      let stale = known
         .as_ref()
         .is_none_or(|(_, at)| app::clock().saturating_sub(*at) > FRESH_FOR);
      if stale && LOOKING.with_borrow_mut(|looking| looking.insert(id)) {
         app::later(0u32, id);
      }
      let text = known?.0?;
      Some(Drawing::words(text, None))
   }

   async fn later(_tag: u32, id: u64) {
      let text = match shared(id).await {
         Ok(found) => summary(&found),
         Err(err) => {
            app::warn(&format!("mutual-server-roles: {err}"));
            None
         },
      };
      FOUND.with_borrow_mut(|found| {
         if found.len() >= REMEMBERED {
            found.clear();
         }
         found.insert(id, (text, app::clock()));
      });
      LOOKING.with_borrow_mut(|looking| looking.remove(&id));
      SECTION.with_borrow(|section| {
         if let Some(section) = section {
            section.refresh(Some(id));
         }
      });
   }
}
