use std::{
   sync::atomic::{
      AtomicU64,
      Ordering,
   },
   time::Duration,
};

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
   pub embeds:   &'a RawValue,
   pub guild_id: Option<&'a str>,
   pub author:   &'a str,
}

fn posted(
   id: &str,
   time: Duration,
   channel_id: &str,
   content: &str,
   options: &Options<'_>,
) -> serde_json::Result<String> {
   let second = Moment::at(time.as_secs().try_into().unwrap_or(0)).iso();
   let mut message = json!({
      "id": id,
      "nonce": id,
      "channel_id": channel_id,
      "type": 0,
      "flags": ONLY_YOU_CAN_SEE_THIS,
      "content": content,
      "embeds": serde_json::to_value(options.embeds)?,
      "timestamp": format!("{second}.{:03}Z", time.subsec_millis()),
      "edited_timestamp": null,
      "author": {
         "id": "0",
         "username": options.author,
         "global_name": options.author,
         "discriminator": "0000",
         "avatar": null,
         "bot": true,
         "public_flags": 0,
      },
      "attachments": [],
      "components": [],
      "mentions": [],
      "mention_roles": [],
      "mention_everyone": false,
      "pinned": false,
      "tts": false,
   });
   if let Some(guild_id) = options.guild_id {
      message["guild_id"] = guild_id.into();
   }
   Ok(message.to_string())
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
