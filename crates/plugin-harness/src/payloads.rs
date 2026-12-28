use std::iter;

use serde_json::{
   Value,
   json,
};

use crate::world::{
   ME,
   Member,
   Said,
   Server,
   World,
   username,
};

const WHEN: &str = "2026-01-01T00:00:00.000000+00:00";

impl World {
   pub fn ready(&self) -> Value {
      let versioned = json!({ "entries": [], "partial": false, "version": 0 });
      json!({
         "v": 9,
         "api_code_version": 1,
         "session_id": "harness",
         "session_type": "normal",
         "auth_session_id_hash": "harness",
         "analytics_token": "harness",
         "resume_gateway_url": "wss://gateway.discord.gg",
         "country_code": "US",
         "geo_ordered_rtc_regions": [],
         "user": self.me(),
         "users": self.people.iter().map(|person| self.user(person.id)).collect::<Value>(),
         "guilds": self.servers.iter().map(|server| self.guild(server)).collect::<Value>(),
         "merged_members": self.servers.iter().map(members).collect::<Value>(),
         "private_channels": [],
         "relationships": [],
         "presences": [],
         "sessions": [],
         "read_state": versioned,
         "user_guild_settings": versioned,
         "experiments": [],
         "guild_experiments": [],
         "guild_join_requests": [],
         "connected_accounts": [],
         "friend_suggestion_count": 0,
         "consents": { "personalization": { "consented": false } },
         "tutorial": null,
         "notes": {},
      })
   }

   pub fn me(&self) -> Value {
      let mut me = self.user(ME);
      me["email"] = "account@harness.invalid".into();
      me["verified"] = true.into();
      me["mfa_enabled"] = false.into();
      me
   }

   fn user(&self, id: u64) -> Value {
      json!({
         "id": id.to_string(),
         "username": username(id),
         "global_name": self.shown_as(id),
         "discriminator": "0",
         "avatar": null,
         "bot": false,
         "flags": 0,
         "public_flags": 0,
         "premium_type": 0,
      })
   }

   fn guild(&self, server: &Server) -> Value {
      let id = server.id.to_string();
      let about = json!({
         "id": id,
         "name": self.server_name(server.id),
         "icon": null,
         "owner_id": ME.to_string(),
         "preferred_locale": "en-US",
         "features": [],
         "afk_timeout": 300,
         "system_channel_flags": 0,
         "verification_level": 0,
         "default_message_notifications": 0,
         "explicit_content_filter": 0,
         "mfa_level": 0,
         "nsfw_level": 0,
         "premium_tier": 0,
      });
      let everyone = json!({
         "id": id,
         "name": "@everyone",
         "permissions": "2248473465835073",
         "position": 0,
         "color": 0,
         "hoist": false,
         "managed": false,
         "mentionable": false,
         "flags": 0,
      });
      let channels = server.channels.iter().enumerate();
      let mut guild = about.clone();
      guild["properties"] = about;
      guild["roles"] = json!([everyone]);
      guild["channels"] = channels
         .map(|(at, channel)| self.channel(&id, at, *channel))
         .collect();
      guild["threads"] = json!([]);
      guild["emojis"] = json!([]);
      guild["stickers"] = json!([]);
      guild["member_count"] = json!(server.members.len() + 1);
      guild["joined_at"] = WHEN.into();
      guild["large"] = false.into();
      guild["lazy"] = true.into();
      guild["data_mode"] = "full".into();
      guild["version"] = 1.into();
      guild
   }

   fn channel(&self, server: &str, at: usize, id: u64) -> Value {
      let last = self.said.iter().rev().find(|said| said.channel == id);
      json!({
         "id": id.to_string(),
         "guild_id": server,
         "type": 0,
         "name": format!("channel-{}", at + 1),
         "position": at,
         "permission_overwrites": [],
         "parent_id": null,
         "topic": null,
         "nsfw": false,
         "last_message_id": last.map(|said| said.id.to_string()),
         "rate_limit_per_user": 0,
         "flags": 0,
      })
   }

   fn message(&self, said: &Said) -> Value {
      json!({
         "id": said.id.to_string(),
         "channel_id": said.channel.to_string(),
         "type": 0,
         "author": self.user(said.author),
         "content": said.content,
         "timestamp": WHEN,
         "edited_timestamp": said.edited.then_some(WHEN),
         "tts": false,
         "pinned": false,
         "mention_everyone": false,
         "mentions": [],
         "mention_roles": [],
         "attachments": [],
         "embeds": [],
         "flags": 0,
      })
   }

   pub fn messages(&self, channel: u64) -> Value {
      let here = self
         .said
         .iter()
         .rev()
         .filter(|said| said.channel == channel);
      here.map(|said| self.message(said)).collect()
   }

   fn in_its_server(&self, channel: u64, mut event: Value) -> Value {
      event["guild_id"] = json!(self.server_of(channel).map(|server| server.to_string()));
      event
   }

   pub fn said(&mut self, channel: u64, author: u64, content: &str) -> Option<Value> {
      self.say(channel, author, content);
      self.last_message()
   }

   pub fn edited(&mut self, content: &str) -> Option<Value> {
      let last = self.said.last_mut()?;
      content.clone_into(&mut last.content);
      last.edited = true;
      self.last_message()
   }

   pub fn deleted(&mut self) -> Option<Value> {
      let Said { id, channel, .. } = self.said.pop()?;
      let event = json!({ "id": id.to_string(), "channel_id": channel.to_string() });
      Some(self.in_its_server(channel, event))
   }

   fn last_message(&self) -> Option<Value> {
      let last = self.said.last()?;
      Some(self.in_its_server(last.channel, self.message(last)))
   }
}

fn members(server: &Server) -> Value {
   let others = server.members.iter().filter(|member| member.person != ME);
   let others = others.map(|member| membership(member.person, Some(member)));
   iter::once(membership(ME, None)).chain(others).collect()
}

fn membership(person: u64, member: Option<&Member>) -> Value {
   json!({
      "user_id": person.to_string(),
      "nick": member.and_then(|member| member.nick.as_deref()),
      "roles": [],
      "joined_at": WHEN,
      "flags": 0,
      "deaf": false,
      "mute": false,
      "pending": false,
   })
}
