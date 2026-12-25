use std::{
   collections::VecDeque,
   sync::{
      Mutex,
      MutexGuard,
      PoisonError,
      atomic::{
         AtomicU64,
         Ordering,
      },
   },
   time::{
      Duration,
      SystemTime,
      UNIX_EPOCH,
   },
};

use serde::Serialize;

use crate::remote::{
   self,
   Reply,
};

const MAX_ENTRIES: usize = 256;
const MAX_BODY: usize = 128 << 10;
const MAX_TOTAL: usize = 4 << 20;

static LOG: Mutex<VecDeque<Exchange>> = Mutex::new(VecDeque::new());
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Serialize)]
struct Exchange {
   id:               u64,
   method:           String,
   path:             String,
   time:             u64,
   request:          Body,
   request_headers:  Vec<Header>,
   response:         Option<Answer>,
   response_headers: Option<Vec<Header>>,
   #[serde(skip_serializing_if = "std::ops::Not::not")]
   plugin:           bool,
}

const CREDENTIALS: [&str; 4] = ["authorization", "proxy-authorization", "cookie", "set-cookie"];
const MASKED: &str = "[redacted]";

#[derive(Serialize)]
struct Header(String, String);

fn headers(pairs: &[(String, String)]) -> Vec<Header> {
   pairs
      .iter()
      .map(|(name, value)| {
         let credential = CREDENTIALS
            .iter()
            .any(|masked| name.eq_ignore_ascii_case(masked));
         Header(
            name.clone(),
            if credential {
               MASKED.to_owned()
            } else {
               value.clone()
            },
         )
      })
      .collect()
}

#[derive(Serialize)]
struct Answer {
   status: i32,
   ms:     u64,
   body:   Body,
}

#[derive(Serialize)]
struct Body {
   size:      usize,
   text:      Option<String>,
   truncated: bool,
}

impl Body {
   fn of(path: &str, bytes: &[u8]) -> Self {
      let kept = &bytes[..bytes.len().min(MAX_BODY)];
      let text = String::from_utf8_lossy(kept).into_owned();
      Self {
         size:      bytes.len(),
         text:      (!secret(path, &text)).then_some(text),
         truncated: kept.len() < bytes.len(),
      }
   }
}

fn secret(path: &str, text: &str) -> bool {
   path.starts_with("/auth/")
      || path.starts_with("/oauth2/")
      || ["\"token\"", "\"password\""]
         .iter()
         .any(|key| text.contains(key))
}

#[derive(Serialize)]
struct Summary<'a> {
   id:     u64,
   method: &'a str,
   path:   &'a str,
   time:   u64,
   status: Option<i32>,
   ms:     Option<u64>,
   size:   Option<usize>,
   #[serde(skip_serializing_if = "std::ops::Not::not")]
   plugin: bool,
}

fn log() -> MutexGuard<'static, VecDeque<Exchange>> {
   LOG.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Exchange {
   fn held(&self) -> usize {
      let answer = self.response.as_ref().map(|answer| &answer.body);
      [Some(&self.request), answer]
         .into_iter()
         .flatten()
         .filter_map(|body| body.text.as_ref())
         .map(String::len)
         .sum()
   }
}

fn trim(log: &mut VecDeque<Exchange>) {
   let mut total = log.iter().map(Exchange::held).sum::<usize>();
   while total > MAX_TOTAL && log.len() > 1 {
      if let Some(oldest) = log.pop_front() {
         total -= oldest.held();
      }
   }
}

pub fn start(method: &str, path: &str, sent: &[(String, String)], body: &[u8]) -> Option<u64> {
   if !remote::enabled() {
      return None;
   }
   let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
   let time = SystemTime::now()
      .duration_since(UNIX_EPOCH)
      .map_or(0, |since| {
         u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
      });
   let entry = Exchange {
      id,
      method: method.to_owned(),
      path: path.to_owned(),
      time,
      request: Body::of(path, body),
      request_headers: headers(sent),
      response: None,
      response_headers: None,
      plugin: false,
   };
   let mut log = log();
   if log.len() == MAX_ENTRIES {
      log.pop_front();
   }
   log.push_back(entry);
   trim(&mut log);
   drop(log);
   Some(id)
}

pub fn sent_for_plugin(id: u64) {
   let mut log = log();
   if let Some(entry) = log.iter_mut().rev().find(|entry| entry.id == id) {
      entry.plugin = true;
   }
}

pub fn finish(id: u64, status: i32, body: &[u8], took: Duration) {
   let mut log = log();
   if let Some(entry) = log.iter_mut().rev().find(|entry| entry.id == id) {
      entry.response = Some(Answer {
         status,
         ms: u64::try_from(took.as_millis()).unwrap_or(u64::MAX),
         body: Body::of(&entry.path, body),
      });
   }
   trim(&mut log);
}

pub fn response_headers(id: u64, received: &[(String, String)]) {
   let mut log = log();
   if let Some(entry) = log.iter_mut().rev().find(|entry| entry.id == id) {
      entry.response_headers = Some(headers(received));
   }
}

pub fn clear() {
   log().clear();
}

#[must_use]
pub fn list() -> Reply {
   let log = log();
   remote::ok_json(
      &log
         .iter()
         .rev()
         .map(|entry| {
            Summary {
               id:     entry.id,
               method: &entry.method,
               path:   &entry.path,
               time:   entry.time,
               status: entry.response.as_ref().map(|answer| answer.status),
               ms:     entry.response.as_ref().map(|answer| answer.ms),
               size:   entry.response.as_ref().map(|answer| answer.body.size),
               plugin: entry.plugin,
            }
         })
         .collect::<Vec<_>>(),
   )
}

#[must_use]
pub fn entry(id: &str) -> Reply {
   let log = log();
   id.parse::<u64>()
      .ok()
      .and_then(|id| log.iter().find(|entry| entry.id == id))
      .map_or_else(
         || remote::err("404 Not Found", "no such request in the log"),
         remote::ok_json,
      )
}

#[cfg(test)]
mod tests {
   use super::*;
   use crate::discord;

   const TOKEN: &str = "mfa.not-a-real-token-but-shaped-like-one";

   fn text(reply: &Reply) -> String {
      String::from_utf8(reply.2.clone()).unwrap()
   }

   #[test]
   fn logs_headers_but_never_credentials() {
      remote::set_flag(true);
      let headers = vec![
         ("Authorization".to_owned(), TOKEN.to_owned()),
         ("X-Super-Properties".to_owned(), "props".to_owned()),
      ];
      let url = "https://discord.com/api/v9/channels/1/messages?limit=50";
      let _ = discord::observe_request("GET", url, &headers, b"");
      let watched = discord::watch_logged("GET", url, &headers, b"{\"q\":1}", None).unwrap();
      discord::log_response_headers(&watched, &[
         ("Set-Cookie".to_owned(), TOKEN.to_owned()),
         ("X-RateLimit-Remaining".to_owned(), "4".to_owned()),
      ]);
      let (status, _) = discord::run_response_hooks(watched, 200, b"[{\"id\":\"2\"}]".to_vec());
      assert_eq!(status, 200);

      let listed = text(&list());
      assert!(listed.contains("/channels/1/messages?limit=50"), "{listed}");
      let id = serde_json::from_str::<serde_json::Value>(&listed).unwrap()[0]["id"]
         .as_u64()
         .unwrap();
      let detail = text(&entry(&id.to_string()));
      let parsed = serde_json::from_str::<serde_json::Value>(&detail).unwrap();
      assert_eq!(parsed["request"]["text"], "{\"q\":1}");
      assert_eq!(parsed["response"]["status"], 200);
      assert_eq!(parsed["response"]["body"]["text"], "[{\"id\":\"2\"}]");
      assert_eq!(
         parsed["request_headers"],
         serde_json::json!([["Authorization", MASKED], ["X-Super-Properties", "props"]])
      );
      assert_eq!(
         parsed["response_headers"],
         serde_json::json!([["Set-Cookie", MASKED], ["X-RateLimit-Remaining", "4"]])
      );
      for reply in [listed, detail] {
         assert!(!reply.contains(TOKEN));
      }
   }

   #[test]
   fn drops_the_oldest_requests_above_the_total() {
      let body = vec![b'a'; MAX_BODY];
      let exchange = |id, body: &[u8]| {
         Exchange {
            id,
            method: "GET".to_owned(),
            path: "/x".to_owned(),
            time: 0,
            request: Body::of("/x", body),
            request_headers: Vec::new(),
            response: None,
            response_headers: None,
            plugin: false,
         }
      };
      let mut log = (0..40).map(|id| exchange(id, &body)).collect::<VecDeque<_>>();
      trim(&mut log);
      assert_eq!(log.len(), MAX_TOTAL / MAX_BODY);
      assert_eq!(log.back().unwrap().id, 39);
      let mut few = (0..200).map(|id| exchange(id, b"{}")).collect::<VecDeque<_>>();
      trim(&mut few);
      assert_eq!(few.len(), 200);
   }

   #[test]
   fn withholds_credential_bodies() {
      assert!(Body::of("/auth/login", b"{}").text.is_none());
      assert!(Body::of("/users/@me", b"{\"token\":\"x\"}").text.is_none());
      assert!(
         Body::of("/users/@me", b"{\"password\":\"x\"}")
            .text
            .is_none()
      );
      assert_eq!(
         Body::of("/users/@me", b"{\"id\":\"1\"}").text.as_deref(),
         Some("{\"id\":\"1\"}")
      );
      let big = Body::of("/x", &vec![b'a'; MAX_BODY + 1]);
      assert!(big.truncated);
      assert_eq!(big.size, MAX_BODY + 1);
   }
}
