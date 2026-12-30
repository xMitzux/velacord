use velacord_sdk::{
   FromJson as _,
   Tree,
   clock,
   data::Kind,
   past::{
      self,
   },
   wording,
};

use super::rights::{
   Asked,
   Overwrite,
   Permissions,
   Role,
   Target,
   work_out,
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
   #[json(name = "type")]
   kind:      Option<u64>,
   parent_id: Option<u64>,
}

#[derive(velacord_sdk::FromJson)]
pub struct Author {
   #[json(usual)]
   pub id:          u64,
   #[json(usual)]
   pub username:    String,
   #[json(usual)]
   pub global_name: String,
}

impl Author {
   pub fn name(&self) -> &str {
      if self.global_name.is_empty() {
         &self.username
      } else {
         &self.global_name
      }
   }

   pub fn name_on(&self, member: &Tree) -> String {
      member
         .text("nick")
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
   pub member:      Tree,
   pub permissions: Permissions,
}

pub fn pad(id: u64) -> String {
   format!("{id:020}")
}

pub fn unpad(key: &str) -> u64 {
   key.parse().unwrap_or(0)
}

pub fn big(value: &Tree) -> u64 {
   value.as_id().unwrap_or(0)
}

fn big_in(value: &Tree, key: &str) -> u64 {
   value.field(key).as_ref().map_or(0, big)
}

pub async fn value_of_row(table: &str, key: &str) -> Result<Option<Tree>, String> {
   let query = format!("SELECT CAST(v AS TEXT) AS v FROM {table} WHERE k = ? LIMIT 1");
   let rows = past::ask(query, vec![key.to_owned()]).await?;
   Ok(rows.named(0, "v").and_then(|text| Tree::parse(&text)))
}

pub fn roles_of(guild: &Tree) -> Vec<Role> {
   let Some(roles) = guild.at("roles") else {
      return Vec::new();
   };
   let listed = if roles.sort() == Kind::Object {
      roles.entries().into_iter().map(|(_, role)| role).collect()
   } else {
      roles.items()
   };
   listed
      .into_iter()
      .filter_map(|role| {
         let role = KnownRole::from_tree(&role)?;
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

fn whose_is(guild: &Tree) -> Option<u64> {
   let nested = guild
      .at("properties")
      .filter(|properties| properties.at("owner_id").is_some());
   let owner = big_in(nested.as_ref().unwrap_or(guild), "owner_id");
   (owner != 0).then_some(owner)
}

fn overwrites_of(channel: &Tree) -> Vec<Overwrite> {
   let Some(listed) = channel.at("permission_overwrites") else {
      return Vec::new();
   };
   listed
      .items()
      .iter()
      .filter_map(|overwrite| {
         let target = match overwrite.id("type")? {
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
   let rows = past::ask(
      "SELECT k, CAST(v AS TEXT) AS v FROM channels WHERE k LIKE ? LIMIT 1".to_owned(),
      vec![format!("%:{}", pad(channel_id))],
   )
   .await?;
   let key = rows
      .named(0, "k")
      .ok_or("Discord hasn't loaded this channel yet. Open it once and try again.")?;
   let server = key.split_once(':').map_or(0, |(server, _)| unpad(server));
   if server == 0 {
      return Err("There are only permissions on servers.".to_owned());
   }
   let stored = rows
      .named(0, "v")
      .and_then(|text| Tree::parse(&text))
      .ok_or("the channel in Discord's cache can't be read")?;
   let mut overwrites = overwrites_of(&stored);
   let channel =
      Channel::from_tree(&stored).ok_or("the channel in Discord's cache has no fields")?;

   let guild = value_of_row("guilds", &pad(server))
      .await?
      .ok_or("Discord hasn't loaded this server yet. Open it once and try again.")?;

   let parent = channel
      .parent_id
      .filter(|parent| *parent != 0 && channel.kind.is_some_and(|kind| THREADS.contains(&kind)));
   if let Some(parent) = parent
      && let Some(parent) =
         value_of_row("channels", &format!("{}:{}", pad(server), pad(parent))).await?
   {
      overwrites = overwrites_of(&parent);
   }

   Ok(Rules {
      server,
      owner: whose_is(&guild),
      channel,
      roles: roles_of(&guild),
      overwrites,
   })
}

pub async fn load(channel_id: u64, user: u64, now: u64) -> Result<Loaded, String> {
   let rules = rules(channel_id).await?;
   let member = value_of_row("members", &format!("{}:{}", pad(rules.server), pad(user)))
      .await?
      .ok_or(
         "This person isn't loaded so far. Look at their profile or the member list, then try again.",
      )?;
   let member_roles = member
      .at("roles")
      .map(|roles| roles.items().iter().map(big).collect::<Vec<_>>())
      .unwrap_or_default();
   let timeout = member
      .at("communication_disabled_until")
      .and_then(|until| clock::read_signed(&until.as_text()?));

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

pub async fn username(user: u64) -> Option<String> {
   let query = "SELECT json_extract(CAST(v AS TEXT), '$.username') FROM users WHERE k = ? LIMIT 1";
   past::first(query, vec![pad(user)])
      .await
      .text(0)
      .and_then(wording::filled)
}

pub async fn who_wrote(message: u64) -> Result<Option<Author>, String> {
   let query = "SELECT CAST(v AS TEXT) FROM messages WHERE k LIKE ? LIMIT 1";
   let found = past::ask(query, vec![format!("%:{}", pad(message))]).await?;
   let message = found.rows.first().and_then(|row| row.tree(0));
   let author = message.and_then(|message| Author::from_tree(&message.at("author")?));
   Ok(author.filter(|author| author.id != 0))
}
