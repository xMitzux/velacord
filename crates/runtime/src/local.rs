use std::{
   sync::atomic::{
      AtomicU64,
      Ordering,
   },
   time::Duration,
};

use serde::Serialize;
use serde_json::{
   json,
   value::RawValue,
};

use crate::{
   calendar::Moment,
   gateway,
   shared::{
      millis,
      unix_time,
   },
};

const FIRST_SNOWFLAKE: u64 = 1_420_070_400_000;
const COUNTED: u64 = 1 << 22;
const ONLY_YOU_CAN_SEE_THIS: u32 = 1 << 6;

pub struct Options<'a> {
   pub author:   &'a str,
   pub guild_id: Option<&'a str>,
   pub embeds:   &'a RawValue,
}

#[derive(Serialize)]
struct Sender<'a> {
   username:      &'a str,
   global_name:   &'a str,
   id:            &'a str,
   discriminator: &'a str,
   public_flags:  u32,
   bot:           bool,
   avatar:        (),
}

#[derive(Serialize)]
struct Posted<'a> {
   author:           Sender<'a>,
   channel_id:       &'a str,
   content:          &'a str,
   embeds:           &'a RawValue,
   flags:            u32,
   #[serde(skip_serializing_if = "Option::is_none")]
   guild_id:         Option<&'a str>,
   id:               &'a str,
   nonce:            &'a str,
   timestamp:        &'a str,
   #[serde(rename = "type")]
   kind:             u8,
   attachments:      [(); 0],
   components:       [(); 0],
   mention_roles:    [(); 0],
   mentions:         [(); 0],
   edited_timestamp: (),
   mention_everyone: bool,
   pinned:           bool,
   tts:              bool,
}

fn posted(
   id: &str,
   time: Duration,
   channel_id: &str,
   content: &str,
   options: &Options<'_>,
) -> serde_json::Result<String> {
   let second = Moment::at(time.as_secs().try_into().unwrap_or(0)).iso();
   serde_json::to_string(&Posted {
      author: Sender {
         username:      options.author,
         global_name:   options.author,
         id:            "0",
         discriminator: "0000",
         public_flags:  0,
         bot:           true,
         avatar:        (),
      },
      channel_id,
      content,
      embeds: options.embeds,
      flags: ONLY_YOU_CAN_SEE_THIS,
      guild_id: options.guild_id,
      id,
      nonce: id,
      timestamp: &format!("{second}.{:03}Z", time.subsec_millis()),
      kind: 0,
      attachments: [],
      components: [],
      mention_roles: [],
      mentions: [],
      edited_timestamp: (),
      mention_everyone: false,
      pinned: false,
      tts: false,
   })
}

fn send(event: &str, data: String) -> bool {
   let event = gateway::event(event);
   event.map(|event| gateway::enqueue(event, data)).is_some()
}

#[must_use]
pub fn add(channel_id: &str, content: &str, options: &Options<'_>) -> Option<String> {
   static MADE: AtomicU64 = AtomicU64::new(0);
   let time = unix_time();
   let since = millis(time).saturating_sub(FIRST_SNOWFLAKE);
   let count = MADE.fetch_add(1, Ordering::Relaxed) % COUNTED;
   let id = (since * COUNTED + count).to_string();
   let message = posted(&id, time, channel_id, content, options).ok()?;
   send("MESSAGE_CREATE", message).then_some(id)
}

#[must_use]
pub fn update(message: String) -> bool {
   send("MESSAGE_UPDATE", message)
}

#[must_use]
pub fn delete(channel_id: &str, id: &str) -> bool {
   let gone = json!({ "channel_id": channel_id, "id": id });
   send("MESSAGE_DELETE", gone.to_string())
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn a_local_message_looks_like_one_from_discord() {
      let embeds = RawValue::from_string("[{\"title\":\"T\"}]".to_owned()).unwrap();
      let mut options = Options {
         author:   "Velacord",
         guild_id: Some("7"),
         embeds:   &embeds,
      };
      let time = Duration::from_millis(1_798_351_869_042);
      let message = |options: &Options<'_>| {
         let message = posted("5", time, "9", "hi \"you\"", options).unwrap();
         serde_json::from_str::<serde_json::Value>(&message).unwrap()
      };
      let mut expected = json!({
         "id": "5", "nonce": "5", "channel_id": "9", "guild_id": "7", "content": "hi \"you\"",
         "type": 0, "flags": 64, "tts": false, "mention_everyone": false, "mentions": [],
         "mention_roles": [], "attachments": [], "embeds": [{ "title": "T" }], "components": [],
         "pinned": false, "timestamp": "2026-12-27T06:11:09.042Z", "edited_timestamp": null,
         "author": {
            "id": "0", "username": "Velacord", "global_name": "Velacord", "discriminator": "0000",
            "avatar": null, "bot": true, "public_flags": 0,
         },
      });
      assert_eq!(message(&options), expected);
      options.guild_id = None;
      expected.as_object_mut().unwrap().remove("guild_id");
      assert_eq!(message(&options), expected);
   }
}
