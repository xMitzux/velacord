use std::{
   collections::BTreeMap,
   mem,
   sync::{
      Arc,
      Mutex,
      atomic::{
         AtomicBool,
         Ordering,
      },
      mpsc,
   },
   task::Waker,
   time::{
      Duration,
      Instant,
   },
};

use super::{
   answer::Answer,
   hooks::RESPONSES,
   path_in_api,
};
use crate::{
   shared::held,
   traffic,
   wasm::{
      rest::rewrite_response,
      session::detach,
   },
};

const PLUGINS_TAKE: Duration = Duration::from_secs(4);
const FORGOTTEN_AFTER: Duration = Duration::from_mins(1);
const MANY: usize = 64;

type Reply = (i32, Vec<u8>);

pub struct PendingCall {
   method: String,
   path:   String,
   hooks:  Vec<u64>,
   since:  Instant,
   logged: Option<u64>,
}

impl PendingCall {
   fn new(method: &str, path: &str, hooks: Vec<u64>) -> Self {
      Self {
         method: method.to_owned(),
         path: path.to_owned(),
         hooks,
         since: Instant::now(),
         logged: None,
      }
   }

   #[must_use]
   pub fn waits_for_plugins(&self) -> bool {
      !self.hooks.is_empty()
   }
}

#[must_use]
pub fn expect_response(method: &str, url: &str) -> Option<PendingCall> {
   let path = path_in_api(url)?;
   let watched = PendingCall::new(method, path, RESPONSES.matching(method, path));
   watched.waits_for_plugins().then_some(watched)
}

#[must_use]
pub fn watch_call(
   method: &str,
   url: &str,
   headers: &[(String, String)],
   body: &[u8],
   watched: Option<PendingCall>,
) -> Option<PendingCall> {
   let path = path_in_api(url);
   let logged = path.and_then(|path| Some((path, traffic::start(method, path, headers, body)?)));
   let Some((path, id)) = logged else {
      return watched;
   };
   let mut watched = watched.unwrap_or_else(|| PendingCall::new(method, path, Vec::new()));
   watched.logged = Some(id);
   Some(watched)
}

pub fn note_response_headers(in_flight: &PendingCall, headers: &[(String, String)]) {
   if let Some(id) = in_flight.logged {
      traffic::response_headers(id, headers);
   }
}

static TRACKED: Mutex<BTreeMap<u64, PendingCall>> = Mutex::new(BTreeMap::new());
static ANY_TRACKED: AtomicBool = AtomicBool::new(false);

fn change<T>(change: impl FnOnce(&mut BTreeMap<u64, PendingCall>) -> T) -> T {
   let mut tracked = held(&TRACKED);
   let changed = change(&mut tracked);
   ANY_TRACKED.store(!tracked.is_empty(), Ordering::Relaxed);
   changed
}

pub fn follow_response(id: u64, in_flight: PendingCall) {
   change(|tracked| {
      if tracked.len() >= MANY {
         tracked.retain(|_, waiting| waiting.since.elapsed() < FORGOTTEN_AFTER);
      }
      tracked.insert(id, in_flight);
   });
}

pub fn claim_response(id: u64) -> Option<PendingCall> {
   let any = ANY_TRACKED.load(Ordering::Relaxed);
   any.then(|| change(|tracked| tracked.remove(&id))).flatten()
}

#[must_use]
pub fn tell_response_watchers(
   in_flight: PendingCall,
   status: i32,
   body: Vec<u8>,
) -> (i32, Vec<u8>) {
   if let Some(id) = in_flight.logged {
      traffic::finish(id, status, &body, in_flight.since.elapsed());
   }
   if !in_flight.waits_for_plugins() {
      return (status, body);
   }
   let PendingCall {
      method,
      path,
      hooks,
      ..
   } = in_flight;
   let what = format!("{method} {path}");
   let (done, reply) = mpsc::channel();
   let original = body.clone();
   detach(move || {
      let reply = rewrite_response((&method, &path), &hooks, status, original);
      if done.send(reply).is_err() {
         log::info!("discord onResponse: an answer came too late");
      }
   });
   reply.recv_timeout(PLUGINS_TAKE).unwrap_or_else(|_| {
      log::warn!("answers: {what} took too long, Discord gets the original");
      (status, body)
   })
}

pub struct Checked(Arc<Answer<Reply>>);

impl Checked {
   #[must_use]
   pub fn poll(&self, waker: &Waker) -> Option<(i32, Vec<u8>)> {
      self.0.poll(waker)
   }
}

struct Original {
   checked: Arc<Answer<Reply>>,
   reply:   Reply,
}

impl Drop for Original {
   fn drop(&mut self) {
      self.checked.settle(mem::take(&mut self.reply));
   }
}

#[must_use]
pub fn check_response(in_flight: PendingCall, status: i32, body: Vec<u8>) -> Checked {
   let checked = Arc::new(Answer::default());
   let original = Original {
      checked: Arc::clone(&checked),
      reply:   (status, body),
   };
   detach(move || {
      let body = original.reply.1.clone();
      original
         .checked
         .settle(tell_response_watchers(in_flight, status, body));
   });
   Checked(checked)
}

#[cfg(test)]
mod tests {
   use super::{
      super::answer::tests::Bell,
      *,
   };

   #[test]
   fn a_check_that_fails_delivers_the_original() {
      let checked = Checked(Arc::default());
      let bell = Arc::new(Bell::default());
      assert!(checked.poll(&Arc::clone(&bell).into()).is_none());
      drop(Original {
         checked: Arc::clone(&checked.0),
         reply:   (200, b"[]".to_vec()),
      });
      assert_eq!(bell.rings(), 1);
      assert_eq!(checked.poll(Waker::noop()), Some((200, b"[]".to_vec())));
   }

   #[test]
   fn a_response_is_handed_out_once_and_forgotten_after_a_while() {
      let old = Instant::now().checked_sub(FORGOTTEN_AFTER).unwrap();
      for id in 0..=MANY as u64 {
         let mut waiting = PendingCall::new("GET", "/", Vec::new());
         waiting.since = if id == 1 { old } else { waiting.since };
         follow_response(id, waiting);
      }
      assert!(claim_response(1).is_none());
      assert!(claim_response(2).is_some());
      assert!(claim_response(2).is_none());
   }

   #[test]
   fn a_response_nobody_waits_for_stays_as_it_is() {
      let watched = PendingCall::new("GET", "/", Vec::new());
      assert_eq!(
         tell_response_watchers(watched, 204, vec![1]),
         (204, vec![1])
      );
      assert!(expect_response("GET", "https://discord.com/api/v9/gateway").is_none());
   }
}
