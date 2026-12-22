use std::{
   sync::Mutex,
   time::{
      Duration,
      Instant,
   },
};

use serde_json::{
   Map,
   Value,
};

const KEEP_FOR: Duration = Duration::from_secs(60);
const REPLY: &str = "message_reference";
const MENTIONS: &str = "allowed_mentions";
const FLAGS: &str = "flags";

struct Held {
   channel: String,
   content: String,
   fields:  Map<String, Value>,
   at:      Instant,
}

static HELD: Mutex<Option<Held>> = Mutex::new(None);

fn is_set(value: Option<&Value>) -> bool {
   match value {
      None | Some(Value::Null) => false,
      Some(Value::Array(items)) => !items.is_empty(),
      Some(Value::Object(fields)) => !fields.is_empty(),
      Some(Value::Number(number)) => number.as_u64() != Some(0),
      Some(_) => true,
   }
}

fn hold(channel: &str, content: &str, payload: &Value, at: Instant) -> Option<Held> {
   let payload = payload.as_object()?;
   let mut fields = Map::new();
   let mut keep = |key: &str| {
      if let Some(value) = payload.get(key).filter(|value| is_set(Some(value))) {
         fields.insert(key.to_owned(), value.clone());
      }
   };
   if is_set(payload.get(REPLY)) {
      keep(REPLY);
      keep(MENTIONS);
   }
   keep(FLAGS);
   (!fields.is_empty()).then(|| {
      Held {
         channel: channel.to_owned(),
         content: content.to_owned(),
         fields,
         at,
      }
   })
}

fn fill(held: Held, channel: &str, content: &str, payload: &mut Value, now: Instant) -> bool {
   if held.channel != channel
      || held.content != content
      || now.saturating_duration_since(held.at) > KEEP_FOR
   {
      return false;
   }
   let Some(payload) = payload.as_object_mut() else {
      return false;
   };
   let mut fields = held.fields;
   let mut changed = false;
   let reply = fields.remove(REPLY);
   let mentions = fields.remove(MENTIONS);
   if let Some(reply) = reply
      && !is_set(payload.get(REPLY))
   {
      payload.insert(REPLY.to_owned(), reply);
      if let Some(mentions) = mentions {
         payload.insert(MENTIONS.to_owned(), mentions);
      }
      changed = true;
   }
   for (key, value) in fields {
      if !is_set(payload.get(&key)) {
         payload.insert(key, value);
         changed = true;
      }
   }
   changed
}

pub fn remember(channel: &str, content: &str, payload: &Value) {
   let held = hold(channel, content, payload, Instant::now());
   if let Ok(mut slot) = HELD.lock() {
      *slot = held;
   }
}

pub fn restore(channel: &str, content: &str, payload: &mut Value) -> bool {
   let held = HELD.lock().ok().and_then(|mut slot| slot.take());
   held.is_some_and(|held| fill(held, channel, content, payload, Instant::now()))
}

#[cfg(test)]
mod tests {
   use serde_json::json;

   use super::*;

   fn again(first: &Value, mut second: Value, content: &str, channel: &str, after: u64) -> (bool, Value) {
      let at = Instant::now();
      let held = hold("1", "pw: x", first, at);
      let changed =
         held.is_some_and(|held| fill(held, channel, content, &mut second, at + Duration::from_secs(after)));
      (changed, second)
   }

   fn reply() -> Value {
      json!({
         "content": "pw: x",
         "nonce": "1",
         "message_reference": {"channel_id": "1", "message_id": "2"},
         "allowed_mentions": {"parse": ["users"], "replied_user": false},
         "attachments": [{"id": "0", "filename": "a.png", "uploaded_filename": "u/a.png"}],
      })
   }

   #[test]
   fn same_text_gets_the_reply_back_but_no_files() {
      let (changed, sent) = again(&reply(), json!({"content": "pw: x", "nonce": "2"}), "pw: x", "1", 5);
      assert!(changed);
      assert_eq!(sent["message_reference"]["message_id"], "2");
      assert_eq!(sent["allowed_mentions"]["replied_user"], false);
      assert!(sent.get("attachments").is_none());
      assert_eq!(sent["nonce"], "2");
   }

   #[test]
   fn other_text_channel_or_time_changes_nothing() {
      let plain = json!({"content": "hello"});
      for (content, channel, after) in [("hello", "1", 5), ("pw: x", "9", 5), ("pw: x", "1", 61)] {
         let (changed, sent) = again(&reply(), plain.clone(), content, channel, after);
         assert!(!changed);
         assert_eq!(sent, plain);
      }
   }

   #[test]
   fn what_the_second_try_brings_wins() {
      let second = json!({
         "content": "pw: x",
         "message_reference": {"message_id": "7"},
         "allowed_mentions": {"replied_user": true},
         "attachments": [{"id": "0", "filename": "b.png"}],
      });
      let (changed, sent) = again(&reply(), second.clone(), "pw: x", "1", 5);
      assert!(!changed);
      assert_eq!(sent, second);
   }

   #[test]
   fn empty_fields_count_as_missing() {
      let second = json!({"content": "pw: x", "attachments": [], "message_reference": null, "flags": 0});
      let mut first = reply();
      first["flags"] = json!(4096);
      let (changed, sent) = again(&first, second, "pw: x", "1", 5);
      assert!(changed);
      assert_eq!(sent["flags"], 4096);
      assert_eq!(sent["attachments"], json!([]));
      assert_eq!(sent["message_reference"]["message_id"], "2");
   }

   #[test]
   fn plain_messages_are_not_held() {
      let plain = json!({"content": "pw: x", "allowed_mentions": {"parse": ["users"]}, "attachments": [], "flags": 0});
      assert!(hold("1", "pw: x", &plain, Instant::now()).is_none());
   }

   #[test]
   fn used_once() {
      remember("5", "a", &json!({"content": "a", "message_reference": {"message_id": "3"}}));
      let mut second = json!({"content": "a"});
      assert!(restore("5", "a", &mut second));
      let mut third = json!({"content": "a"});
      assert!(!restore("5", "a", &mut third));
      assert_eq!(third, json!({"content": "a"}));
   }
}
