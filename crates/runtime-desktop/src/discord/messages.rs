use std::{
   thread,
   time::{
      Duration,
      SystemTime,
      UNIX_EPOCH,
   },
};

use phoenix_runtime::{
   account,
   calendar::Moment,
   discord::{
      RequestVerdict,
      path_in_api,
      watch_request,
   },
   gateway,
};
use serde_json::{
   Value,
   json,
};

use super::{
   local,
   request::{
      Request,
      Sent,
   },
};
use crate::{
   image_metadata,
   sends,
};

const SHOWN_FOR: Duration = Duration::from_millis(400);

fn is_number(text: &str) -> bool {
   !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

fn in_channel(path: &str) -> Option<(&str, &str)> {
   let path = path.split(['?', '#']).next()?;
   let (channel, rest) = path.strip_prefix("/channels/")?.split_once('/')?;
   is_number(channel).then_some((channel, rest))
}

fn sent_to(method: &str, path: &str) -> Option<String> {
   let (channel, rest) = in_channel(path)?;
   (method.eq_ignore_ascii_case("POST") && rest == "messages").then(|| channel.to_owned())
}

fn changes_a_message(method: &str, path: &str) -> bool {
   let edits = || {
      let message = in_channel(path)?.1.strip_prefix("messages/")?;
      Some(method.eq_ignore_ascii_case("PATCH") && is_number(message))
   };
   sent_to(method, path).is_some() || edits() == Some(true)
}

pub fn decide(sent: &Sent<'_>) -> RequestVerdict {
   let Sent {
      method,
      url,
      headers,
      body,
   } = sent;
   account::nudge();
   if let Some(cleaned) = image_metadata::cleaned(method, url, body) {
      return RequestVerdict::Replace(cleaned);
   }
   let channel = path_in_api(url).and_then(|path| sent_to(method, path));
   let changed = match channel.map(|channel| sends::intercept(&channel, body)) {
      None | Some(RequestVerdict::Pass) => None,
      Some(RequestVerdict::Replace(body)) => Some(body),
      Some(decided) => return decided,
   };
   let action = watch_request(method, url, headers, changed.as_deref().unwrap_or(body));
   match changed {
      Some(body) if matches!(action, RequestVerdict::Pass) => RequestVerdict::Replace(body),
      _ => action,
   }
}

pub fn stop(request: &mut Request<'_>) {
   let sent = unsafe { request.read() };
   if !(looks_sent(request, &sent) || fails(request, &sent)) {
      request.send_nowhere();
   }
}

pub fn respond(request: &mut Request<'_>, status: u16, body: Vec<u8>) {
   if answer(request, status, body) {
      return;
   }
   log::error!("requests: nobody listens locally, this one is dropped");
   let sent = unsafe { request.read() };
   if !fails(request, &sent) {
      request.send_nowhere();
   }
}

fn answer(request: &mut Request<'_>, status: u16, body: Vec<u8>) -> bool {
   local::answering(status, body, |url| request.send_to(url).then_some(())).is_some()
}

fn fails(request: &mut Request<'_>, sent: &Sent<'_>) -> bool {
   path_in_api(&sent.url).is_some_and(|path| changes_a_message(&sent.method, path))
      && local::missing().is_some_and(|url| request.send_to(&url))
}

fn looks_sent(request: &mut Request<'_>, sent: &Sent<'_>) -> bool {
   let placeholder = || {
      let channel = sent_to(&sent.method, path_in_api(&sent.url)?)?;
      let author = account::person_signed_in()?;
      let deleted = gateway::event("MESSAGE_DELETE")?;
      Some((deleted, Placeholder::new(channel, author, sent.body)?))
   };
   let Some((deleted, message)) = placeholder() else {
      return false;
   };
   let shown = message.shown(&now()).to_string();
   if !answer(request, 200, shown.into_bytes()) {
      return false;
   }
   thread::spawn(move || {
      thread::sleep(SHOWN_FOR);
      gateway::enqueue(deleted, message.gone().to_string());
   });
   true
}

struct Placeholder {
   channel: String,
   author:  u64,
   nonce:   String,
   content: String,
}

impl Placeholder {
   fn new(channel: String, author: u64, body: &[u8]) -> Option<Self> {
      let sent = serde_json::from_slice::<Value>(body).ok()?;
      let nonce = match &sent["nonce"] {
         Value::String(nonce) => nonce.clone(),
         nonce => nonce.as_u64()?.to_string(),
      };
      is_number(&nonce).then(|| {
         Self {
            channel,
            author,
            nonce,
            content: sent["content"].as_str().unwrap_or_default().to_owned(),
         }
      })
   }

   fn shown(&self, now: &str) -> Value {
      let nothing = || Value::Array(Vec::new());
      json!({
         "id": self.nonce,
         "nonce": self.nonce,
         "channel_id": self.channel,
         "type": 0,
         "flags": 0,
         "content": self.content,
         "timestamp": now,
         "edited_timestamp": null,
         "author": {
            "id": self.author.to_string(),
            "username": "",
            "global_name": null,
            "discriminator": "0",
            "avatar": null,
         },
         "tts": false,
         "pinned": false,
         "mention_everyone": false,
         "mentions": nothing(),
         "mention_roles": nothing(),
         "attachments": nothing(),
         "embeds": nothing(),
         "components": nothing(),
      })
   }

   fn gone(&self) -> Value {
      json!({ "id": self.nonce, "channel_id": self.channel })
   }
}

fn now() -> String {
   let since = SystemTime::now().duration_since(UNIX_EPOCH);
   written(since.map_or(0, |since| since.as_secs().cast_signed()))
}

fn written(seconds: i64) -> String {
   let Moment {
      year,
      month,
      day,
      hour,
      minute,
      second,
   } = Moment::at(seconds);
   format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.000000+00:00")
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn sending_and_editing_are_told_apart_from_the_rest() {
      for (method, path, sends, writes) in [
         ("POST", "/channels/42/messages", true, true),
         (
            "post",
            "/channels/123456789012345678/messages?nonce=1",
            true,
            true,
         ),
         ("PATCH", "/channels/42/messages/15?x=1", false, true),
         ("PATCH", "/channels/42/messages/15/reactions", false, false),
         ("POST", "/channels/42/messages/15/ack", false, false),
         ("DELETE", "/channels/42/messages/15", false, false),
         ("GET", "/channels/42/messages", false, false),
         ("POST", "/channels/abc/messages", false, false),
         ("POST", "/channels//messages", false, false),
         ("POST", "/channels/42/typing", false, false),
         ("POST", "/science", false, false),
         ("GET", "/users/@me", false, false),
      ] {
         assert_eq!(sent_to(method, path).is_some(), sends, "{method} {path}");
         assert_eq!(changes_a_message(method, path), writes, "{method} {path}");
      }
      let channel = sent_to("POST", "/channels/42/messages#x");
      assert_eq!(channel.as_deref(), Some("42"));
   }

   #[test]
   fn a_stopped_message_looks_sent_and_then_gone() {
      let new = |body: &str| Placeholder::new("42".to_owned(), 7, body.as_bytes());
      let message = new(r#"{"content":"hi","nonce":"123"}"#).unwrap();
      let shown = message.shown("now");
      for (field, value) in [
         ("id", "123"),
         ("nonce", "123"),
         ("channel_id", "42"),
         ("content", "hi"),
         ("timestamp", "now"),
      ] {
         assert_eq!(shown[field], value, "{field}");
      }
      assert_eq!(shown["author"]["id"], "7");
      assert_eq!(shown["embeds"], json!([]));
      assert_eq!(message.gone(), json!({ "id": "123", "channel_id": "42" }));
      assert_eq!(new(r#"{"nonce":5}"#).unwrap().nonce, "5");
      for body in [
         r#"{"content":"hi"}"#,
         r#"{"nonce":""}"#,
         r#"{"nonce":"a1"}"#,
         "[]",
         "x",
      ] {
         assert!(new(body).is_none(), "{body}");
      }
   }

   #[test]
   fn times_are_written_as_discord_does() {
      assert_eq!(written(0), "1970-01-01T00:00:00.000000+00:00");
      assert_eq!(written(1_798_434_367), "2026-12-28T05:06:07.000000+00:00");
   }
}
