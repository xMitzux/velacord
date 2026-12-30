use std::{
   collections::{
      HashMap,
      HashSet,
   },
   sync::{
      LazyLock,
      Mutex,
      PoisonError,
   },
};

use phoenix_runtime::IdKind;

#[allow(
   dead_code,
   reason = "Developer and Team are ready for people who join the team"
)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
   Owner,
   Developer,
   Team,
}

impl Role {
   #[must_use]
   pub(crate) const fn label(self) -> &'static str {
      match self {
         Self::Owner => "Owner",
         Self::Developer => "Developer",
         Self::Team => "Team",
      }
   }
}

pub(crate) struct Member {
   pub(crate) name: &'static str,
   pub(crate) id:   u64,
   pub(crate) role: Role,
}

pub(crate) const TEAM_NAME: &str = "Velacord team";

pub(crate) const TEAM: &[Member] = &[Member {
   name: "Mitzu",
   id:   167_646_770_556_305_408,
   role: Role::Owner,
}];

#[must_use]
pub(crate) fn by_team(author: Option<&str>) -> bool {
   let Some(author) = author.map(str::trim).filter(|author| !author.is_empty()) else {
      return true;
   };
   let lower = author.to_lowercase();
   lower == "velacord"
      || lower == TEAM_NAME.to_lowercase()
      || lower == "the velacord team"
      || TEAM
         .iter()
         .any(|member| lower == member.name.to_lowercase())
}

#[derive(Clone)]
pub(crate) struct Profile {
   pub(crate) name:   String,
   pub(crate) handle: Option<String>,
   pub(crate) avatar: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Table {
   User,
   Server,
   Channel,
}

#[derive(Clone)]
struct Found {
   name:   Option<String>,
   handle: Option<String>,
   avatar: Option<String>,
}

static FOUND: LazyLock<Mutex<HashMap<(Table, u64), Option<Found>>>> =
   LazyLock::new(|| Mutex::new(HashMap::new()));
static ASKED: LazyLock<Mutex<HashSet<(Table, u64)>>> = LazyLock::new(|| Mutex::new(HashSet::new()));

fn stock_avatar(id: u64) -> String {
   format!(
      "https://cdn.discordapp.com/embed/avatars/{}.png",
      (id >> 22) % 6
   )
}

#[must_use]
pub(crate) fn profile(member: &Member, then: impl Fn() + Send + 'static) -> Profile {
   let found = known(Table::User, member.id, then).flatten();
   Profile {
      name:   found
         .as_ref()
         .and_then(|found| found.name.clone())
         .unwrap_or_else(|| member.name.to_owned()),
      handle: found.as_ref().and_then(|found| found.handle.clone()),
      avatar: found
         .and_then(|found| found.avatar)
         .unwrap_or_else(|| stock_avatar(member.id)),
   }
}

#[must_use]
pub(crate) fn id_name(
   kind: IdKind,
   id: &str,
   then: impl Fn() + Clone + Send + 'static,
) -> Option<String> {
   let id: u64 = id.parse().ok()?;
   let tables: &[Table] = match kind {
      IdKind::Users => &[Table::User],
      IdKind::Servers => &[Table::Server],
      IdKind::Channels => &[Table::Channel],
      IdKind::Any => &[Table::User, Table::Server, Table::Channel],
   };
   tables.iter().find_map(|table| {
      let found = known(*table, id, then.clone())??;
      let name = found.name?;
      Some(match table {
         Table::Channel if !name.starts_with('#') && !name.starts_with("DM") => format!("#{name}"),
         _ => name,
      })
   })
}

fn known(table: Table, id: u64, then: impl Fn() + Send + 'static) -> Option<Option<Found>> {
   if let Some(found) = FOUND
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .get(&(table, id))
   {
      return Some(found.clone());
   }
   if ASKED
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .insert((table, id))
   {
      std::thread::spawn(move || {
         let found = search_person(table, id);
         FOUND
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert((table, id), found);
         then();
      });
   }
   None
}

fn row(table: &str, sql_key: &str, key: String) -> Option<serde_json::Value> {
   let files = phoenix_runtime::state()?.folder_for_files();
   let database = phoenix_runtime::store::database(&files).ok()?;
   let rows = phoenix_runtime::store::query(
      &database,
      &format!("SELECT CAST(v AS TEXT) AS v FROM {table} WHERE k {sql_key} ? LIMIT 1"),
      &[key],
   )
   .ok()?;
   serde_json::from_str(rows.first("v")?.text()?).ok()
}

fn asked_discord(id: u64) -> Option<serde_json::Value> {
   discord_json(&format!("/users/{id}/profile"))
      .and_then(|profile| profile.get("user").cloned())
      .or_else(|| discord_json(&format!("/users/{id}")))
}

fn discord_json(path: &str) -> Option<serde_json::Value> {
   let response = match crate::discord::send("GET", path, Vec::new(), Vec::new()) {
      Ok(response) => response,
      Err(err) => {
         log::info!("people: {path}: {err}");
         return None;
      },
   };
   if !(200..300).contains(&response.status) {
      log::info!("people: {path}: status {}", response.status);
      return None;
   }
   serde_json::from_slice(&response.body).ok()
}

fn text(value: &serde_json::Value, key: &str) -> Option<String> {
   value
      .get(key)?
      .as_str()
      .map(str::trim)
      .filter(|text| !text.is_empty())
      .map(str::to_owned)
}

fn search_person(table: Table, id: u64) -> Option<Found> {
   match table {
      Table::User => {
         let user = row("users", "=", format!("{id:020}"))
            .filter(|user| text(user, "avatar").is_some())
            .or_else(|| asked_discord(id))?;
         let handle = text(&user, "username");
         let avatar = text(&user, "avatar")
            .map(|hash| format!("https://cdn.discordapp.com/avatars/{id}/{hash}.png?size=64"));
         Some(Found {
            name: text(&user, "global_name").or_else(|| handle.clone()),
            handle,
            avatar,
         })
      },
      Table::Server => {
         let guild = row("guilds", "=", format!("{id:020}"))?;
         let properties = guild.get("properties").unwrap_or(&guild);
         Some(Found {
            name:   text(properties, "name"),
            handle: None,
            avatar: None,
         })
      },
      Table::Channel => {
         let channel = row("channels", "LIKE", format!("%:{id:020}"))?;
         let name = text(&channel, "name").or_else(|| {
            let recipient = channel
               .get("recipient_ids")?
               .as_array()?
               .first()?
               .as_str()?
               .parse::<u64>()
               .ok()?;
            let user = search_person(Table::User, recipient)?;
            Some(format!("DM with {}", user.name?))
         });
         Some(Found {
            name,
            handle: None,
            avatar: None,
         })
      },
   }
}
