use std::{
   collections::VecDeque,
   ops::Not,
   sync::Mutex,
   time::Duration,
};

use serde::Serialize;

use crate::{
   fetch::Headers,
   remote::{
      self,
      Reply,
   },
   shared::{
      held,
      millis,
      unix_time,
   },
};

const MOST_EXCHANGES: usize = 256;
const MOST_OF_A_BODY: usize = 128 << 10;
const MOST_TOGETHER: usize = 4 << 20;

const SECRET_HEADERS: [&str; 4] = [
   "authorization",
   "proxy-authorization",
   "cookie",
   "set-cookie",
];
const SECRET_PATHS: [&str; 2] = ["/auth/", "/oauth2/"];
const SECRET_KEYS: [&str; 2] = ["\"token\"", "\"password\""];
const HIDDEN: &str = "[redacted]";

fn shown(headers: &[(String, String)]) -> Headers {
   let is_secret = |name: &str| {
      let mut secrets = SECRET_HEADERS.iter();
      secrets.any(|secret| name.eq_ignore_ascii_case(secret))
   };
   let shown = headers.iter().map(|(name, value)| {
      let value = if is_secret(name) { HIDDEN } else { value };
      (name.clone(), value.to_owned())
   });
   shown.collect()
}

#[derive(Clone, Serialize)]
struct Body {
   size:      usize,
   text:      Option<String>,
   truncated: bool,
}

impl Body {
   fn new(path: &str, bytes: &[u8]) -> Self {
      let (start, rest) = bytes.split_at(bytes.len().min(MOST_OF_A_BODY));
      let text = String::from_utf8_lossy(start);
      let secret = SECRET_PATHS.iter().any(|secret| path.starts_with(secret))
         || SECRET_KEYS.iter().any(|key| text.contains(key));
      Self {
         size:      bytes.len(),
         text:      secret.not().then(|| text.into_owned()),
         truncated: !rest.is_empty(),
      }
   }

   fn kept(&self) -> usize {
      self.text.as_deref().map_or(0, str::len)
   }
}

#[derive(Serialize)]
struct Answer {
   body:   Body,
   ms:     u64,
   status: i32,
}

#[derive(Serialize)]
struct Exchange {
   id:               u64,
   method:           String,
   path:             String,
   #[serde(skip_serializing_if = "<&bool>::not")]
   plugin:           bool,
   time:             u64,
   request:          Body,
   request_headers:  Headers,
   response:         Option<Answer>,
   response_headers: Option<Headers>,
}

#[derive(Serialize)]
struct Overview<'a> {
   id:     u64,
   method: &'a str,
   path:   &'a str,
   #[serde(skip_serializing_if = "<&bool>::not")]
   plugin: bool,
   time:   u64,
   ms:     Option<u64>,
   size:   Option<usize>,
   status: Option<i32>,
}

impl Exchange {
   fn overview(&self) -> Overview<'_> {
      let answer = self.response.as_ref();
      Overview {
         id:     self.id,
         method: &self.method,
         path:   &self.path,
         plugin: self.plugin,
         time:   self.time,
         ms:     answer.map(|answer| answer.ms),
         size:   answer.map(|answer| answer.body.size),
         status: answer.map(|answer| answer.status),
      }
   }

   fn kept(&self) -> usize {
      let answer = self.response.as_ref();
      self.request.kept() + answer.map_or(0, |answer| answer.body.kept())
   }
}

#[derive(Default)]
struct Log {
   exchanges: VecDeque<Exchange>,
   last:      u64,
}

static LOG: Mutex<Log> = Mutex::new(Log {
   exchanges: VecDeque::new(),
   last:      0,
});

impl Log {
   fn add(
      &mut self,
      time: u64,
      method: &str,
      path: &str,
      headers: &[(String, String)],
      body: &[u8],
   ) -> u64 {
      self.last += 1;
      self.exchanges.push_back(Exchange {
         id: self.last,
         method: method.to_owned(),
         path: path.to_owned(),
         plugin: false,
         time,
         request: Body::new(path, body),
         request_headers: shown(headers),
         response: None,
         response_headers: None,
      });
      self.forget_old();
      self.last
   }

   fn change(&mut self, id: u64, change: impl FnOnce(&mut Exchange)) {
      let mut latest_first = self.exchanges.iter_mut().rev();
      if let Some(exchange) = latest_first.find(|exchange| exchange.id == id) {
         change(exchange);
      }
   }

   fn forget_old(&mut self) {
      let (mut count, mut bytes) = (0, 0);
      let mut latest_first = self.exchanges.iter().rev();
      let too_old = latest_first.position(|exchange| {
         count += 1;
         bytes += exchange.kept();
         count > MOST_EXCHANGES || (bytes > MOST_TOGETHER && count > 1)
      });
      if let Some(kept) = too_old {
         self.exchanges.drain(..self.exchanges.len() - kept);
      }
   }
}

pub fn start(method: &str, path: &str, headers: &[(String, String)], body: &[u8]) -> Option<u64> {
   let time = millis(unix_time());
   remote::enabled().then(|| held(&LOG).add(time, method, path, headers, body))
}

pub fn note_sent_by_plugin(id: u64) {
   held(&LOG).change(id, |exchange| exchange.plugin = true);
}

pub fn response_headers(id: u64, headers: &[(String, String)]) {
   held(&LOG).change(id, |exchange| {
      exchange.response_headers = Some(shown(headers))
   });
}

pub fn finish(id: u64, status: i32, body: &[u8], took: Duration) {
   let mut log = held(&LOG);
   log.change(id, |exchange| {
      exchange.response = Some(Answer {
         body: Body::new(&exchange.path, body),
         ms: millis(took),
         status,
      });
   });
   log.forget_old();
}

pub fn clear() {
   held(&LOG).exchanges.clear();
}

#[must_use]
pub fn list() -> Reply {
   let log = held(&LOG);
   let latest_first = log.exchanges.iter().rev();
   remote::answer_json(&latest_first.map(Exchange::overview).collect::<Vec<_>>())
}

#[must_use]
pub fn entry(id: &str) -> Reply {
   let log = held(&LOG);
   let id = id.parse::<u64>().ok();
   match log
      .exchanges
      .iter()
      .find(|exchange| Some(exchange.id) == id)
   {
      Some(exchange) => remote::answer_json(exchange),
      None => remote::err("404 Not Found", "the log has no request like that"),
   }
}

#[cfg(test)]
mod tests {
   use serde_json::{
      Value,
      json,
   };

   use super::*;
   use crate::discord;

   const TOKEN: &str = "a login that only this test knows";

   fn pair(name: &str, value: &str) -> (String, String) {
      (name.to_owned(), value.to_owned())
   }

   #[test]
   fn an_exchange_is_logged_without_its_token() {
      let read = |reply: Reply| {
         let text = String::from_utf8(reply.2).unwrap();
         assert!(!text.contains(TOKEN));
         serde_json::from_str::<Value>(&text).unwrap()
      };
      remote::set_flag(true);
      let sent = [
         pair("Authorization", TOKEN),
         pair("X-Super-Properties", "props"),
      ];
      let url = "https://discord.com/api/v9/channels/1/messages?limit=50";
      let _ = discord::watch_request("GET", url, &sent, b"");
      let watched = discord::watch_call("GET", url, &sent, b"{\"q\":1}", None).unwrap();
      let received = [
         pair("Set-Cookie", TOKEN),
         pair("X-RateLimit-Remaining", "4"),
      ];
      discord::note_response_headers(&watched, &received);
      let body = b"[{\"id\":\"2\"}]".to_vec();
      assert_eq!(discord::tell_response_watchers(watched, 200, body).0, 200);

      let overview = read(list())[0].clone();
      assert_eq!(overview["path"], "/channels/1/messages?limit=50");
      assert_eq!(
         (&overview["status"], &overview["size"]),
         (&json!(200), &json!(12))
      );
      let exchange = read(entry(&overview["id"].to_string()));
      assert_eq!(exchange["request"]["text"], "{\"q\":1}");
      assert_eq!(exchange["response"]["body"]["text"], "[{\"id\":\"2\"}]");
      let expected = json!([["Authorization", HIDDEN], ["X-Super-Properties", "props"]]);
      assert_eq!(exchange["request_headers"], expected);
      let expected = json!([["Set-Cookie", HIDDEN], ["X-RateLimit-Remaining", "4"]]);
      assert_eq!(exchange["response_headers"], expected);
      assert_eq!(entry("x").0, "404 Not Found");
   }

   #[test]
   fn old_exchanges_make_room() {
      let mut log = Log::default();
      for _ in 0..MOST_EXCHANGES + 5 {
         log.add(0, "GET", "/x", &[], b"{}");
      }
      assert_eq!(log.exchanges.len(), MOST_EXCHANGES);
      assert_eq!(log.exchanges.front().map(|exchange| exchange.id), Some(6));
      for _ in 0..40 {
         log.add(0, "GET", "/x", &[], &[b'a'; MOST_OF_A_BODY]);
      }
      assert_eq!(log.exchanges.len(), MOST_TOGETHER / MOST_OF_A_BODY);
      assert_eq!(
         log.exchanges.back().map(|exchange| exchange.id),
         Some(log.last)
      );
   }

   #[test]
   fn bodies_with_credentials_stay_out() {
      let kept = |path, body: &str| Body::new(path, body.as_bytes()).text;
      assert_eq!(kept("/auth/login", "{}"), None);
      assert_eq!(kept("/oauth2/x", "{}"), None);
      assert_eq!(kept("/users/@me", "{\"token\":\"x\"}"), None);
      assert_eq!(kept("/users/@me", "{\"password\":\"x\"}"), None);
      assert_eq!(
         kept("/users/@me", "{\"id\":\"1\"}").as_deref(),
         Some("{\"id\":\"1\"}")
      );
      let long = Body::new("/x", &[b'a'; MOST_OF_A_BODY + 1]);
      assert!(long.truncated && long.size == MOST_OF_A_BODY + 1);
      assert_eq!(long.kept(), MOST_OF_A_BODY);
   }
}
