use super::{
   FromJson as _,
   clock::read_time,
   rights::{
      Asked,
      Overwrite,
      Permissions,
      Role,
      Target,
      work_out,
   },
   velacord::plugin::{
      json::{
         Kind,
         Value,
      },
      stores::{
         Cell,
         Rows,
         sql,
      },
   },
};

const THREADS: [u64; 3] = [10, 11, 12];

#[derive(velacord_sdk::FromJson)]
struct KnownRole {
   id:          Option<u64>,
   permissions: Option<u64>,
   name:        Option<String>,
   position:    Option<u32>,
   color:       Option<u32>,
}

#[derive(velacord_sdk::FromJson)]
pub struct Channel {
   pub name:  Option<String>,
   #[json(rename = "type")]
   kind:      Option<u64>,
   parent_id: Option<u64>,
}

#[derive(velacord_sdk::FromJson)]
pub struct Author {
   #[json(default)]
   pub id:          u64,
   #[json(default)]
   pub username:    String,
   #[json(default)]
   pub global_name: String,
}

impl Author {
   pub fn name(&self) -> &str {
      if self.global_name.is_empty() { &self.username } else { &self.global_name }
   }

   pub fn name_on(&self, member: &Value) -> String {
      member
         .get("nick")
         .and_then(|nick| nick.text())
         .filter(|nick| !nick.is_empty())
         .unwrap_or_else(|| self.name().to_owned())
   }
}

pub struct Rules {
   server:         u64,
   owner:          Option<u64>,
   pub channel:    Channel,
   pub roles:      Vec<Role>,
   pub overwrites: Vec<Overwrite>,
}

pub struct Loaded {
   pub channel:     Channel,
   pub member:      Value,
   pub permissions: Permissions,
}

pub fn pad(id: u64) -> String {
   format!("{id:020}")
}

pub fn unpad(key: &str) -> u64 {
   key.parse().unwrap_or(0)
}

pub fn big(value: &Value) -> u64 {
   value.unsigned().unwrap_or(0)
}

fn big_in(value: &Value, key: &str) -> u64 {
   value.get(key).as_ref().map_or(0, big)
}

fn text_in(rows: &Rows, column: &str) -> Option<String> {
   let at = rows.columns.iter().position(|name| name == column)?;
   match rows.rows.first()?.get(at)? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
      _ => None,
   }
}

pub async fn row_value(table: &str, key: &str) -> Result<Option<Value>, String> {
   let query = format!("SELECT CAST(v AS TEXT) AS v FROM {table} WHERE k = ? LIMIT 1");
   let rows = sql(query, vec![key.to_owned()]).await?;
   Ok(text_in(&rows, "v").and_then(|text| Value::parse(&text)))
}

pub fn roles_of(guild: &Value) -> Vec<Role> {
   let Some(roles) = guild.get("roles") else {
      return Vec::new();
   };
   let listed = if roles.kind() == Kind::Object {
      roles.entries().into_iter().map(|(_, role)| role).collect()
   } else {
      roles.items()
   };
   listed
      .into_iter()
      .filter_map(|role| {
         let role = KnownRole::from_json(role)?;
         Some(Role {
            id:          role.id?,
            permissions: role.permissions?,
            name:        role.name.unwrap_or_default(),
            position:    role.position.unwrap_or(0),
            color:       role.color.unwrap_or(0),
         })
      })
      .collect()
}

fn owner_of(guild: &Value) -> Option<u64> {
   let nested = guild.get("properties").filter(|properties| properties.get("owner_id").is_some());
   let owner = big_in(nested.as_ref().unwrap_or(guild), "owner_id");
   (owner != 0).then_some(owner)
}

fn overwrites_of(channel: &Value) -> Vec<Overwrite> {
   let Some(listed) = channel.get("permission_overwrites") else {
      return Vec::new();
   };
   listed
      .items()
      .iter()
      .filter_map(|overwrite| {
         let target = match overwrite.get("type")?.unsigned()? {
            0 => Target::Role,
            1 => Target::Member,
            _ => return None,
         };
         Some(Overwrite {
            id: big_in(overwrite, "id"),
            target,
            allow: big_in(overwrite, "allow"),
            deny: big_in(overwrite, "deny"),
         })
      })
      .collect()
}

pub async fn rules(channel_id: u64) -> Result<Rules, String> {
   let rows = sql(
      "SELECT k, CAST(v AS TEXT) AS v FROM channels WHERE k LIKE ? LIMIT 1".to_owned(),
      vec![format!("%:{}", pad(channel_id))],
   )
   .await?;
   let key = text_in(&rows, "k").ok_or("Discord hasn't loaded this channel yet. Open it once and try again.")?;
   let server = key.split_once(':').map_or(0, |(server, _)| unpad(server));
   if server == 0 {
      return Err("Permissions only exist in servers.".to_owned());
   }
   let stored = text_in(&rows, "v")
      .and_then(|text| Value::parse(&text))
      .ok_or("the channel in Discord's cache can't be read")?;
   let mut overwrites = overwrites_of(&stored);
   let channel = Channel::from_json(stored).ok_or("the channel in Discord's cache has no fields")?;

   let guild = row_value("guilds", &pad(server))
      .await?
      .ok_or("Discord hasn't loaded this server yet. Open it once and try again.")?;

   let parent = channel
      .parent_id
      .filter(|parent| *parent != 0 && channel.kind.is_some_and(|kind| THREADS.contains(&kind)));
   if let Some(parent) = parent
      && let Some(parent) = row_value("channels", &format!("{}:{}", pad(server), pad(parent))).await?
   {
      overwrites = overwrites_of(&parent);
   }

   Ok(Rules {
      server,
      owner: owner_of(&guild),
      channel,
      roles: roles_of(&guild),
      overwrites,
   })
}

pub async fn load(channel_id: u64, user: u64, now: u64) -> Result<Loaded, String> {
   let rules = rules(channel_id).await?;
   let member = row_value("members", &format!("{}:{}", pad(rules.server), pad(user)))
      .await?
      .ok_or(
         "Discord hasn't loaded this member yet. Open the member list or their profile first.",
      )?;
   let member_roles = member
      .get("roles")
      .map(|roles| roles.items().iter().map(big).collect::<Vec<_>>())
      .unwrap_or_default();
   let timeout = member
      .get("communication_disabled_until")
      .and_then(|until| read_time(&until.text()?));

   let permissions = work_out(&Asked {
      server: rules.server,
      owner: rules.owner,
      user,
      roles: &rules.roles,
      member_roles: &member_roles,
      overwrites: &rules.overwrites,
      timeout,
      now: i64::try_from(now).unwrap_or(i64::MAX),
   });

   Ok(Loaded {
      channel: rules.channel,
      member,
      permissions,
   })
}

pub async fn username(user_id: u64) -> Option<String> {
   let rows = sql(
      "SELECT json_extract(CAST(v AS TEXT), '$.username') AS u FROM users WHERE k = ? LIMIT 1"
         .to_owned(),
      vec![pad(user_id)],
   )
   .await
   .ok()?;
   text_in(&rows, "u").filter(|name| !name.is_empty())
}

pub async fn author_of(message: u64) -> Result<Option<Author>, String> {
   let rows = sql(
      "SELECT CAST(v AS TEXT) AS v FROM messages WHERE k LIKE ? LIMIT 1".to_owned(),
      vec![format!("%:{}", pad(message))],
   )
   .await?;
   let author = text_in(&rows, "v")
      .and_then(|text| Value::parse(&text)?.get("author"))
      .and_then(Author::from_json)
      .filter(|author| author.id != 0);
   Ok(author)
}
