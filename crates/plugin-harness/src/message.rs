use serde_json::{
   Value,
   json,
};

use crate::{
   shape::Json,
   world::{
      ME,
      username,
   },
};

pub struct Event {
   pub name: &'static str,
   pub data: Value,
}

impl From<(&'static str, Value)> for Event {
   fn from((name, data): (&'static str, Value)) -> Self {
      Self { name, data }
   }
}

impl From<&Message> for Event {
   fn from(message: &Message) -> Self {
      Self {
         name: "MESSAGE_CREATE",
         data: message.0.clone(),
      }
   }
}

#[derive(Default)]
pub struct Voice {
   pub person:  u64,
   pub channel: Option<u64>,
   pub server:  Option<u64>,
   pub muted:   bool,
   pub streams: bool,
}

impl From<Voice> for Event {
   fn from(voice: Voice) -> Self {
      let id = |id: u64| id.to_string();
      let data = json!({
         "user_id": id(voice.person),
         "channel_id": voice.channel.map(id),
         "guild_id": voice.server.map(id),
         "session_id": "session",
         "self_mute": voice.muted,
         "self_stream": voice.streams,
      });
      Self::from(("VOICE_STATE_UPDATE", data))
   }
}

#[derive(Clone)]
pub struct Message(Value);

impl Message {
   #[must_use]
   pub fn new(id: u64) -> Self {
      Self(json!({
         "id": id.to_string(),
         "channel_id": "1",
         "author": { "id": (ME + 1).to_string(), "username": "someone", "bot": false },
         "content": "",
         "flags": 0,
         "embeds": [],
         "attachments": [],
      }))
   }

   fn with(mut self, field: &str, value: impl Into<Value>) -> Self {
      self.0[field] = value.into();
      self
   }

   fn adding(mut self, list: &str, item: Value) -> Self {
      if let Some(items) = self.0[list].as_array_mut() {
         items.push(item);
      }
      self
   }

   #[must_use]
   pub fn author(mut self, person: u64) -> Self {
      self.0["author"]["id"] = person.to_string().into();
      self
   }

   #[must_use]
   pub fn framed(mut self) -> Self {
      self.0["author"]["avatar_decoration_data"] = json!({ "asset": "a_sparkles" });
      self
   }

   #[must_use]
   pub fn text(self, text: &str) -> Self {
      self.with("content", text)
   }

   #[must_use]
   pub fn channel(self, channel: u64) -> Self {
      self.with("channel_id", channel.to_string())
   }

   #[must_use]
   pub fn server(self, server: u64) -> Self {
      self.with("guild_id", server.to_string())
   }

   #[must_use]
   pub fn nonce(self, nonce: u64) -> Self {
      self.with("nonce", nonce.to_string())
   }

   #[must_use]
   pub fn flags(self, flags: u64) -> Self {
      self.with("flags", flags)
   }

   #[must_use]
   pub fn answering(self, original: u64, writer: u64) -> Self {
      let original = original.to_string();
      let author = json!({ "id": writer.to_string(), "username": username(writer) });
      self
         .with("type", 19)
         .with("message_reference", json!({ "message_id": original }))
         .with(
            "referenced_message",
            json!({ "id": original, "author": author }),
         )
   }

   #[must_use]
   pub fn pinging(self, person: u64) -> Self {
      let person = json!({ "id": person.to_string(), "username": username(person) });
      self.with("mentions", json!([person]))
   }

   #[must_use]
   pub fn file(self, name: &str) -> Self {
      let number = self.0["attachments"].as_array().map_or(0, Vec::len) + 1;
      let folder = self.0["id"].as_str().unwrap_or_default();
      let file = json!({
         "id": number.to_string(),
         "filename": name,
         "url": format!("https://cdn.discordapp.com/attachments/{folder}/{number}/{name}"),
         "content_type": content_type(name),
      });
      self.adding("attachments", file)
   }

   #[must_use]
   pub fn link(self, url: &str) -> Self {
      self.adding("embeds", json!({ "url": url }))
   }

   #[must_use]
   pub fn picture(self, url: &str) -> Self {
      let embed = json!({ "url": url, "type": "image", "thumbnail": { "url": url } });
      self.adding("embeds", embed)
   }

   #[must_use]
   pub fn private(self) -> Self {
      self.with("channel_type", 1)
   }

   #[must_use]
   pub fn video(self, url: &str, title: &str) -> Self {
      self.adding("embeds", json!({ "url": url, "title": title }))
   }

   pub(crate) fn id(&self) -> u64 {
      let id = self.0["id"].as_str().and_then(|id| id.parse().ok());
      id.expect("a message has a number")
   }

   pub(crate) fn checked(&self) -> String {
      Json::written("MESSAGE_CREATE", self.0.clone())
         .whole()
         .to_string()
   }

   #[must_use]
   pub const fn json(&self) -> &Value {
      &self.0
   }
}

fn content_type(file: &str) -> &'static str {
   const KNOWN: [(&str, &str); 5] = [
      (".gif", "image/gif"),
      (".jpeg", "image/jpeg"),
      (".jpg", "image/jpeg"),
      (".mp4", "video/mp4"),
      (".png", "image/png"),
   ];
   let known = KNOWN.iter().find(|(ending, _)| file.ends_with(ending));
   known.map_or("application/octet-stream", |(_, kind)| kind)
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn everything_a_message_can_carry_has_its_shape() {
      let message = Message::new(900)
         .author(5)
         .framed()
         .text("hi")
         .channel(6)
         .server(7)
         .nonce(8)
         .flags(4)
         .file("a.png")
         .file("b.zip")
         .link("https://example.com/")
         .video("https://example.com/v", "A video");
      let sent = Event::from(&message);
      let sent = Json::written(sent.name, sent.data);
      assert_eq!(sent.at("/author/id"), "5");
      assert_eq!(sent.each("/attachments", "id"), ["1", "2"]);
      assert_eq!(
         sent.at("/attachments/1/url"),
         "https://cdn.discordapp.com/attachments/900/2/b.zip"
      );
      assert_eq!(sent.at("/embeds/1/title"), "A video");
   }

   #[test]
   fn a_voice_state_has_its_shape_in_and_out_of_a_call() {
      for channel in [None, Some(5)] {
         let state = Event::from(Voice {
            person: 4,
            channel,
            ..Voice::default()
         });
         let state = Json::written(state.name, state.data);
         assert_eq!(state.maybe("/channel_id").is_some(), channel.is_some());
      }
   }
}
