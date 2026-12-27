use std::collections::{
   HashMap,
   HashSet,
};

use crate::velacord::plugin::json::Value;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Sound {
   Open,
   Muted,
   Deafened,
}

#[derive(Clone, Copy)]
struct Seat {
   server:  Option<u64>,
   channel: u64,
   sound:   Sound,
}

#[derive(Default)]
pub struct Voices {
   seats:   HashMap<u64, Vec<Seat>>,
   shown:   HashMap<u64, Sound>,
   touched: HashSet<u64>,
}

pub fn number(json: &Value, key: &str) -> Option<u64> {
   json.get(key)?.unsigned()
}

pub fn list(json: &Value, key: &str) -> Vec<Value> {
   json.get(key).map(|list| list.items()).unwrap_or_default()
}

fn yes(json: &Value, key: &str) -> bool {
   json.get(key)
      .and_then(|value| value.boolean())
      .unwrap_or(false)
}

fn sound_of(voice: &Value) -> Sound {
   if yes(voice, "self_deaf") || yes(voice, "deaf") {
      Sound::Deafened
   } else if yes(voice, "self_mute") || yes(voice, "mute") {
      Sound::Muted
   } else {
      Sound::Open
   }
}

impl Voices {
   pub fn sound(&self, user: u64) -> Option<Sound> {
      self.shown.get(&user).copied()
   }

   fn leave(&mut self, gone: impl Fn(&Seat) -> bool) {
      let touched = &mut self.touched;
      self.seats.retain(|user, seats| {
         let before = seats.len();
         seats.retain(|seat| !gone(seat));
         if seats.len() != before {
            touched.insert(*user);
         }
         !seats.is_empty()
      });
   }

   pub fn read(&mut self, voice: &Value, server: Option<u64>) {
      let Some(user) = number(voice, "user_id") else {
         return;
      };
      let server = number(voice, "guild_id").or(server);
      self.stand_up(user, server);
      if let Some(channel) = number(voice, "channel_id") {
         self.seats.entry(user).or_default().push(Seat {
            server,
            channel,
            sound: sound_of(voice),
         });
      }
   }

   pub fn stand_up(&mut self, user: u64, server: Option<u64>) {
      self.touched.insert(user);
      if let Some(seats) = self.seats.get_mut(&user) {
         seats.retain(|seat| seat.server != server);
         if seats.is_empty() {
            self.seats.remove(&user);
         }
      }
   }

   pub fn read_server(&mut self, guild: &Value) {
      let server = number(guild, "id");
      if server.is_none() || guild.get("voice_states").is_none() {
         return;
      }
      self.leave(|seat| seat.server == server);
      for voice in list(guild, "voice_states") {
         self.read(&voice, server);
      }
   }

   pub fn forget_servers(&mut self) {
      self.leave(|seat| seat.server.is_some());
   }

   pub fn forget_server(&mut self, server: u64) {
      self.leave(|seat| seat.server == Some(server));
   }

   pub fn forget_call(&mut self, channel: u64) {
      self.leave(|seat| seat.server.is_none() && seat.channel == channel);
   }

   pub fn changed(&mut self) -> Vec<u64> {
      let mut changed = Vec::new();
      for user in std::mem::take(&mut self.touched) {
         let now = self
            .seats
            .get(&user)
            .and_then(|seats| seats.iter().map(|seat| seat.sound).max());
         let before = match now {
            Some(sound) => self.shown.insert(user, sound),
            None => self.shown.remove(&user),
         };
         if before != now {
            changed.push(user);
         }
      }
      changed
   }
}
