use std::collections::HashMap;

use velacord_sdk::Tree;

use crate::shared::{
   flag,
   snowflake,
   word,
};

pub const ADMINISTRATOR: u64 = 1 << 3;
pub const VIEW_CHANNEL: u64 = 1 << 10;
pub const SEND_MESSAGES: u64 = 1 << 11;

#[derive(Clone)]
pub struct Role {
   pub id:          u64,
   pub name:        String,
   pub color:       u32,
   pub position:    i64,
   pub permissions: u64,
   pub managed:     bool,
}

#[derive(Clone)]
pub struct Overwrite {
   pub id:     u64,
   pub member: bool,
   pub allow:  u64,
   pub deny:   u64,
}

fn bits(value: Option<Tree>) -> u64 {
   let Some(value) = value else {
      return 0;
   };
   value
      .as_text()
      .and_then(|text| text.trim().parse().ok())
      .or_else(|| value.as_id())
      .unwrap_or(0)
}

pub fn role_color(role: &Tree) -> u32 {
   let plain = role.id("color").unwrap_or(0);
   let primary = role.id("colors/primary_color").unwrap_or(0);
   u32::try_from(if plain != 0 { plain } else { primary }).unwrap_or(0) & 0x00FF_FFFF
}

pub fn roles_of(guild: &Tree) -> Vec<Role> {
   guild
      .list("roles")
      .into_iter()
      .filter_map(|role| {
         Some(Role {
            id:          snowflake(role.at("id"))?,
            name:        word(&role, "name").unwrap_or_else(|| "Unnamed role".to_owned()),
            color:       role_color(&role),
            position:    role.whole("position").unwrap_or(0),
            permissions: bits(role.at("permissions")),
            managed:     flag(&role, "managed"),
         })
      })
      .collect()
}

pub fn overwrites_of(channel: &Tree) -> Vec<Overwrite> {
   channel
      .list("permission_overwrites")
      .into_iter()
      .filter_map(|entry| {
         let kind = entry
            .at("type")
            .and_then(|kind| {
               kind
                  .as_id()
                  .or_else(|| kind.as_text().map(|text| u64::from(text == "member")))
            })
            .unwrap_or(0);
         Some(Overwrite {
            id:     snowflake(entry.at("id"))?,
            member: kind == 1,
            allow:  bits(entry.at("allow")),
            deny:   bits(entry.at("deny")),
         })
      })
      .collect()
}

pub struct Server {
   pub guild:    u64,
   pub owner:    Option<u64>,
   pub everyone: u64,
   pub roles:    HashMap<u64, u64>,
}

impl Server {
   pub fn new(guild: u64, owner: Option<u64>, roles: &[Role]) -> Self {
      Self {
         guild,
         owner,
         everyone: roles
            .iter()
            .find(|role| role.id == guild)
            .map_or(0, |role| role.permissions),
         roles: roles
            .iter()
            .map(|role| (role.id, role.permissions))
            .collect(),
      }
   }

   pub fn allowed(&self, user: Option<u64>, member_roles: &[u64], overwrites: &[Overwrite]) -> u64 {
      if user.is_some() && user == self.owner {
         return u64::MAX;
      }
      let mut granted = self.everyone;
      for role in member_roles {
         granted |= self.roles.get(role).copied().unwrap_or(0);
      }
      if granted & ADMINISTRATOR != 0 {
         return u64::MAX;
      }
      if let Some(everyone) = overwrites
         .iter()
         .find(|entry| !entry.member && entry.id == self.guild)
      {
         granted &= !everyone.deny;
         granted |= everyone.allow;
      }
      let (mut allow, mut deny) = (0, 0);
      for entry in overwrites.iter().filter(|entry| {
         !entry.member && entry.id != self.guild && member_roles.contains(&entry.id)
      }) {
         allow |= entry.allow;
         deny |= entry.deny;
      }
      granted &= !deny;
      granted |= allow;
      if let Some(user) = user
         && let Some(personal) = overwrites
            .iter()
            .find(|entry| entry.member && entry.id == user)
      {
         granted &= !personal.deny;
         granted |= personal.allow;
      }
      granted
   }
}
