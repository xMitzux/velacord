use std::{
   iter,
   sync::{
      LazyLock,
      Mutex,
      MutexGuard,
      PoisonError,
   },
};

use base64::{
   Engine as _,
   engine::general_purpose::STANDARD,
};
use serde_json::{
   Value,
   json,
};

pub const ME: u64 = 1;

const LOWEST_ID: u64 = 1_000_000;
const FIRST_MESSAGE: u64 = 2_000_000;

static WORLD: LazyLock<Mutex<World>> = LazyLock::new(Mutex::default);

pub fn world() -> MutexGuard<'static, World> {
   WORLD.lock().unwrap_or_else(PoisonError::into_inner)
}

#[must_use]
pub fn username(person: u64) -> String {
   format!("user{person}")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bond {
   Friend  = 1,
   Blocked = 2,
}

pub struct Person {
   pub id:       u64,
   pub shown_as: Option<String>,
   pub bond:     Option<Bond>,
}

pub struct Member {
   pub person:          u64,
   pub nick:            Option<String>,
   pub timed_out_until: Option<String>,
}

pub struct Server {
   pub id:       u64,
   pub channels: Vec<u64>,
   pub members:  Vec<Member>,
   pub counted:  (u64, u64),
}

pub struct Said {
   pub id:      u64,
   pub channel: u64,
   pub author:  u64,
   pub content: String,
   pub edited:  bool,
}

#[derive(Default)]
pub struct World {
   pub people:  Vec<Person>,
   pub servers: Vec<Server>,
   pub dms:     Vec<u64>,
   pub groups:  Vec<u64>,
   pub said:    Vec<Said>,
   pub open:    Option<u64>,
   pub locale:  Option<String>,
   pub private: bool,
   settings:    Option<Vec<u8>>,
   devices:     Vec<Value>,
   gifs:        Vec<String>,
   ids:         u64,
   messages:    u64,
}

impl World {
   const fn new_id(&mut self) -> u64 {
      self.ids += 1;
      LOWEST_ID + self.ids - 1
   }

   pub fn add_person(&mut self) -> u64 {
      let id = self.new_id();
      self.people.push(Person {
         id,
         shown_as: None,
         bond: None,
      });
      id
   }

   pub fn person(&mut self, id: u64) -> &mut Person {
      let found = self.people.iter_mut().find(|person| person.id == id);
      found.unwrap_or_else(|| panic!("nobody here has the ID {id}"))
   }

   pub fn with_new_server(&mut self) -> u64 {
      let id = self.new_id();
      self.servers.push(Server {
         id,
         channels: Vec::new(),
         members: Vec::new(),
         counted: (0, 0),
      });
      id
   }

   pub fn server(&mut self, id: u64) -> &mut Server {
      let found = self.servers.iter_mut().find(|server| server.id == id);
      found.unwrap_or_else(|| panic!("no server here has the ID {id}"))
   }

   pub fn add_member(&mut self, server: u64, person: u64) -> &mut Member {
      let members = &mut self.server(server).members;
      members.push(Member {
         person,
         nick: None,
         timed_out_until: None,
      });
      let last = members.len() - 1;
      &mut members[last]
   }

   pub fn with_new_channel(&mut self, server: u64) -> u64 {
      let id = self.new_id();
      self.server(server).channels.push(id);
      id
   }

   pub fn open_dm(&mut self) -> u64 {
      let id = self.new_id();
      self.dms.push(id);
      self.open = Some(id);
      id
   }

   pub fn open_group(&mut self) -> u64 {
      let id = self.new_id();
      self.groups.push(id);
      id
   }

   pub fn server_of(&self, channel: u64) -> Option<u64> {
      let holds = |server: &&Server| server.channels.contains(&channel);
      self.servers.iter().find(holds).map(|server| server.id)
   }

   pub fn server_name(&self, id: u64) -> String {
      let before = self.servers.iter().take_while(|server| server.id != id);
      format!("server {}", before.count() + 1)
   }

   pub fn shown_as(&self, id: u64) -> Option<&str> {
      let person = self.people.iter().find(|person| person.id == id)?;
      person.shown_as.as_deref()
   }

   pub fn add_device(&mut self, os: &str, app: &str, place: &str) {
      let known = [("os", os), ("platform", app), ("location", place)];
      let known = known.into_iter().filter(|(_, value)| !value.is_empty());
      self.devices.push(
         known
            .map(|(name, value)| (name.to_owned(), json!(value)))
            .collect(),
      );
   }

   pub fn add_favorite_gif(&mut self, link: &str) {
      self.gifs.push(link.to_owned());
   }

   pub fn save_settings(&mut self, settings: &str) {
      self.settings = STANDARD.decode(settings).ok();
   }

   pub fn saved_settings(&self) -> Option<&[u8]> {
      self.settings.as_deref()
   }

   pub fn say(&mut self, channel: u64, author: u64, content: &str) -> u64 {
      let id = FIRST_MESSAGE + self.messages;
      self.messages += 1;
      self.said.push(Said {
         id,
         channel,
         author,
         content: content.to_owned(),
         edited: false,
      });
      id
   }

   pub fn reply(&self, route: &str) -> Option<Value> {
      if route.starts_with("GET /users/@me/guilds?with_counts=true") {
         return Some(self.servers.iter().map(counted).collect());
      }
      match route {
         "GET /auth/sessions" => Some(self.sessions()),
         "GET /users/@me/settings-proto/2" => Some(self.gifs_kept()),
         _ => None,
      }
   }

   fn sessions(&self) -> Value {
      let this = json!({ "os": "Linux", "platform": "Discord Client" });
      let sessions = iter::once(&this)
         .chain(&self.devices)
         .enumerate()
         .map(|(at, device)| json!({ "id_hash": format!("session{at}"), "client_info": device }))
         .collect::<Value>();
      json!({ "user_sessions": sessions })
   }

   fn gifs_kept(&self) -> Value {
      let mut list = Vec::new();
      for (link, order) in self.gifs.iter().zip(1_u8..) {
         let mut gif = part(2, link.as_bytes());
         gif.extend([5 << 3, order]);
         let entry = [part(1, link.as_bytes()), part(2, &gif)].concat();
         list.extend(part(1, &entry));
      }
      json!({ "settings": STANDARD.encode(part(2, &list)) })
   }
}

fn counted(server: &Server) -> Value {
   let (members, online) = server.counted;
   json!({
      "id": server.id.to_string(),
      "approximate_member_count": members,
      "approximate_presence_count": online,
   })
}

fn part(field: u8, content: &[u8]) -> Vec<u8> {
   let mut coded = vec![field << 3 | 2];
   let mut left = content.len();
   while left > 0x7F {
      coded.push(left.to_le_bytes()[0] | 0x80);
      left >>= 7;
   }
   coded.push(left.to_le_bytes()[0]);
   coded.extend_from_slice(content);
   coded
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn a_long_part_carries_its_length_in_two_bytes() {
      assert_eq!(part(2, b"ab"), [0x12, 2, b'a', b'b']);
      let long = part(1, &[7; 300]);
      assert_eq!((&long[..3], long.len()), (&[0x0A, 0xAC, 0x02][..], 303));
   }

   #[test]
   fn ids_follow_each_other_whatever_is_added() {
      let mut world = World::default();
      let server = world.with_new_server();
      let channel = world.with_new_channel(server);
      let person = world.add_person();
      assert_eq!([server, channel, person], [
         LOWEST_ID,
         LOWEST_ID + 1,
         LOWEST_ID + 2
      ]);
      assert_eq!(world.server_of(channel), Some(server));
      let dm = world.open_dm();
      assert_eq!((world.open, world.server_of(dm)), (Some(dm), None));
   }

   #[test]
   fn a_device_leaves_out_what_is_not_known() {
      let mut world = World::default();
      world.add_device("", "", "Berlin");
      let sessions = world.reply("GET /auth/sessions").unwrap();
      assert_eq!(
         sessions["user_sessions"][1],
         json!({ "id_hash": "session1", "client_info": { "location": "Berlin" } })
      );
   }
}
