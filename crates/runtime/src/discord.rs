use std::{
   collections::{
      HashMap,
      VecDeque,
   },
   sync::{
      Arc,
      Condvar,
      LazyLock,
      Mutex,
      MutexGuard,
      OnceLock,
      PoisonError,
      Weak,
      atomic::{
         AtomicUsize,
         Ordering,
      },
      mpsc,
   },
   task::Waker,
   thread,
   time::{
      Duration,
      Instant,
   },
};

use crate::{
   fetch::Response,
   permissions::{
      Permission,
      Permissions,
   },
};

pub const TIMEOUT: Duration = Duration::from_secs(30);
pub const AUTHORIZE_TIMEOUT: Duration = Duration::from_secs(600);

#[derive(Debug, flub::Error)]
pub enum DiscordError {
   #[error("Phoenix has not made an API request as this account yet, so there is no session")]
   NoSession,
   #[error("{path}: not a path under the API base")]
   Path { path: String },
   #[error("Phoenix's bridge is not up yet")]
   NoBridge,
   #[error("this platform cannot reach Phoenix's session yet")]
   Unsupported,
   #[error("Phoenix's host names are not read yet")]
   NoHostNames,
   #[error("{path}: no answer in {} seconds", TIMEOUT.as_secs())]
   Timeout { path: String },
   #[error("{path}: {message}")]
   Network { path: String, message: String },
   #[error("authorize: could not open Phoenix's authorize screen: {message}")]
   Open { message: String },
   #[error("authorize: the user did not authorize in {} minutes", AUTHORIZE_TIMEOUT.as_secs() / 60)]
   NotAuthorized,
   #[error("authorize: the user declined")]
   Declined,
   #[error("phoenix has not started")]
   NotStarted,
   #[error("this client has no command layer, or no account has signed in yet")]
   NoCommands,
   #[error("{name} waits on Discord's async runtime, which plugins cannot run yet")]
   CommandPending { name: String },
   #[error("{name}: {message}")]
   Command { name: String, message: String },
}

pub fn command(name: &str, args: &str) -> Result<String, DiscordError> {
   #[derive(serde::Deserialize)]
   #[serde(untagged)]
   enum Reply {
      Ok { ok: serde_json::Value },
      Err { error: String },
   }
   let failed = |message: String| {
      DiscordError::Command {
         name: name.to_owned(),
         message,
      }
   };
   let mut request = serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(args)
      .map_err(|err| failed(format!("arguments are not a JSON object: {err}")))?;
   request.insert("type".to_owned(), name.into());
   let reply = crate::platform()
      .ok_or(DiscordError::NotStarted)?
      .command(name, &serde_json::Value::Object(request).to_string())?;
   match serde_json::from_str::<Reply>(&reply) {
      Ok(Reply::Ok { ok }) => Ok(ok.to_string()),
      Ok(Reply::Err { error }) => Err(failed(error)),
      Err(_) => Err(failed("the reply has neither ok nor error".to_owned())),
   }
}

#[derive(Clone, Default)]
pub struct RequestFilter {
   pub method:        Option<String>,
   pub path_prefix:   Option<String>,
   pub path_suffix:   Option<String>,
   pub path_includes: Option<String>,
}

impl RequestFilter {
   #[must_use]
   pub fn matches(&self, method: &str, path: &str) -> bool {
      if let Some(expected) = &self.method
         && !method.eq_ignore_ascii_case(expected)
      {
         return false;
      }
      let clean = path.split(['?', '#']).next().unwrap_or(path);
      if let Some(prefix) = &self.path_prefix
         && !clean.starts_with(prefix.as_str())
      {
         return false;
      }
      if let Some(suffix) = &self.path_suffix
         && !clean.ends_with(suffix.as_str())
      {
         return false;
      }
      if let Some(needle) = &self.path_includes
         && !path.contains(needle.as_str())
      {
         return false;
      }
      true
   }
}

struct RequestHook {
   id:          u64,
   plugin:      String,
   filter:      RequestFilter,
   permissions: Arc<Permissions>,
   needs:       Permission,
}

impl RequestHook {
   fn matches(&self, method: &str, path: &str) -> bool {
      self.filter.matches(method, path) && self.permissions.allows(self.needs)
   }
}

static REQUEST_HOOKS: LazyLock<Mutex<Vec<RequestHook>>> = LazyLock::new(Mutex::default);
static REQUEST_HOOK_COUNT: AtomicUsize = AtomicUsize::new(0);
static RESPONSE_HOOKS: LazyLock<Mutex<Vec<RequestHook>>> = LazyLock::new(Mutex::default);
static RESPONSE_HOOK_COUNT: AtomicUsize = AtomicUsize::new(0);

pub enum RequestAction {
   Pass,
   Drop,
   Replace(Vec<u8>),
   Respond { status: u16, body: Vec<u8> },
}

const REQUEST_HOOK_TIMEOUT: Duration = Duration::from_secs(60);

pub enum Observed {
   Now(RequestAction),
   Later(Later),
}

impl Observed {
   #[must_use]
   pub fn now_or_pass(self) -> RequestAction {
      match self {
         Self::Now(action) => action,
         Self::Later(later) => {
            crate::after_js_hooks(
               RequestAction::Pass,
               &later.wasm,
               &later.method,
               &later.path,
               &later.body,
            )
         },
      }
   }
}

#[derive(Default)]
struct Slot {
   action:    Option<RequestAction>,
   settled:   bool,
   abandoned: bool,
   waker:     Option<Waker>,
}

#[derive(Default)]
pub struct Verdict {
   slot: Mutex<Slot>,
}

impl Verdict {
   fn lock(&self) -> MutexGuard<'_, Slot> {
      self.slot.lock().unwrap_or_else(PoisonError::into_inner)
   }

   pub fn settle(&self, action: RequestAction) {
      let mut slot = self.lock();
      if slot.settled {
         return;
      }
      slot.settled = true;
      slot.action = Some(action);
      let waker = slot.waker.take();
      drop(slot);
      if let Some(waker) = waker {
         waker.wake();
      }
   }

   fn now(&self) -> Option<RequestAction> {
      self.lock().action.take()
   }

   fn waiting(&self) -> bool {
      let slot = self.lock();
      !slot.settled && !slot.abandoned
   }

   fn expire_later(self: &Arc<Self>) -> bool {
      static STARTED: OnceLock<bool> = OnceLock::new();
      let started = STARTED.get_or_init(|| {
         thread::Builder::new()
            .name("velacord-request-hook".to_owned())
            .spawn(expire_pending)
            .is_ok()
      });
      if !started {
         return false;
      }
      PENDING
         .queue
         .lock()
         .unwrap_or_else(PoisonError::into_inner)
         .push_back((Instant::now() + REQUEST_HOOK_TIMEOUT, Arc::downgrade(self)));
      PENDING.added.notify_one();
      true
   }
}

#[derive(Default)]
struct Pending {
   queue: Mutex<VecDeque<(Instant, Weak<Verdict>)>>,
   added: Condvar,
}

static PENDING: LazyLock<Pending> = LazyLock::new(Pending::default);

fn expire_pending() {
   let added = &PENDING.added;
   let mut queue = PENDING.queue.lock().unwrap_or_else(PoisonError::into_inner);
   loop {
      let Some((deadline, verdict)) = queue.front().map(|(at, verdict)| (*at, verdict.upgrade()))
      else {
         queue = added.wait(queue).unwrap_or_else(PoisonError::into_inner);
         continue;
      };
      let Some(verdict) = verdict.filter(|verdict| verdict.waiting()) else {
         queue.pop_front();
         continue;
      };
      let now = Instant::now();
      if deadline > now {
         queue = added
            .wait_timeout(queue, deadline - now)
            .unwrap_or_else(PoisonError::into_inner)
            .0;
         continue;
      }
      queue.pop_front();
      drop(queue);
      log::warn!("onRequest: a hook's promise took over 60s, dropping the request");
      verdict.settle(RequestAction::Drop);
      queue = PENDING.queue.lock().unwrap_or_else(PoisonError::into_inner);
   }
}

pub struct Later {
   verdict: Arc<Verdict>,
   wasm:    Vec<u64>,
   method:  String,
   path:    String,
   body:    Vec<u8>,
}

impl Later {
   #[must_use]
   pub fn poll(&self, waker: &Waker) -> Option<RequestAction> {
      let js = {
         let mut slot = self.verdict.lock();
         if !slot.settled {
            if !slot
               .waker
               .as_ref()
               .is_some_and(|kept| kept.will_wake(waker))
            {
               slot.waker = Some(waker.clone());
            }
            return None;
         }
         slot.action.take()?
      };
      Some(crate::after_js_hooks(
         js,
         &self.wasm,
         &self.method,
         &self.path,
         &self.body,
      ))
   }
}

impl Drop for Later {
   fn drop(&mut self) {
      self.verdict.lock().abandoned = true;
   }
}

const PER_REQUEST: [&str; 8] = [
   "accept-encoding",
   "connection",
   "content-length",
   "content-type",
   "host",
   "transfer-encoding",
   "x-audit-log-reason",
   "x-context-properties",
];

#[derive(Clone)]
struct Session {
   base:    String,
   headers: Vec<(String, String)>,
}

impl Session {
   fn authorization(&self) -> Option<&str> {
      authorization(&self.headers)
   }
}

fn authorization(headers: &[(String, String)]) -> Option<&str> {
   headers
      .iter()
      .find(|(name, _)| name.eq_ignore_ascii_case("authorization"))
      .map(|(_, value)| value.as_str())
}

const MAX_SESSIONS: usize = 16;

#[must_use]
pub fn token_of(credential: &str, user: u64) -> bool {
   use base64::{
      Engine,
      engine::general_purpose::{
         STANDARD_NO_PAD,
         URL_SAFE_NO_PAD,
      },
   };
   let token = credential.strip_prefix("Bot ").unwrap_or(credential);
   let head = token.split('.').next().unwrap_or_default().trim_end_matches('=');
   [STANDARD_NO_PAD, URL_SAFE_NO_PAD].iter().any(|engine| {
      engine
         .decode(head)
         .ok()
         .and_then(|bytes| String::from_utf8(bytes).ok())
         .and_then(|text| text.parse::<u64>().ok())
         == Some(user)
   })
}

#[derive(Clone, Copy)]
pub enum Account<'a> {
   Latest,
   Holding(&'a dyn Fn(&str) -> bool),
}

#[derive(Default)]
struct Sessions {
   list: Vec<Session>,
}

impl Sessions {
   fn record(&mut self, base: &str, headers: Vec<(String, String)>) -> bool {
      let Some(credential) = authorization(&headers) else {
         return false;
      };
      if let Some(at) = self
         .list
         .iter()
         .position(|session| session.authorization() == Some(credential))
      {
         self.list.remove(at);
      } else if self.list.len() >= MAX_SESSIONS {
         self.list.remove(0);
      }
      self.list.push(Session {
         base: base.to_owned(),
         headers,
      });
      true
   }

   fn latest(&self) -> Option<&Session> {
      self.list.last()
   }

   fn of(&self, account: Account<'_>) -> Option<&Session> {
      match account {
         Account::Latest => self.latest(),
         Account::Holding(holds) => {
            self
               .list
               .iter()
               .rev()
               .find(|session| session.authorization().is_some_and(holds))
         },
      }
   }
}

static SESSIONS: LazyLock<Mutex<Sessions>> = LazyLock::new(Mutex::default);

pub struct InFlight {
   method: String,
   path:   String,
   hooks:  Vec<u64>,
   at:     Instant,
   logged: Option<u64>,
}

impl InFlight {
   #[must_use]
   pub fn waits_for_plugins(&self) -> bool {
      !self.hooks.is_empty()
   }
}

static IN_FLIGHT: LazyLock<Mutex<HashMap<u64, InFlight>>> = LazyLock::new(Mutex::default);
static IN_FLIGHT_COUNT: AtomicUsize = AtomicUsize::new(0);

fn record_session(url: &str, headers: &[(String, String)]) {
   let Some(base) = api_base(url) else {
      return;
   };
   let headers = headers
      .iter()
      .filter(|(name, _)| !PER_REQUEST.contains(&name.to_ascii_lowercase().as_str()))
      .cloned()
      .collect::<Vec<_>>();
   let mut sessions = SESSIONS.lock().unwrap_or_else(PoisonError::into_inner);
   let first = sessions.latest().is_none();
   if sessions.record(base, headers) && first {
      log::info!("discord: API session found at {base}");
   }
}

#[must_use]
pub fn signed_in() -> bool {
   SESSIONS
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .latest()
      .is_some()
}

#[must_use]
pub fn observe_request(
   method: &str,
   url: &str,
   headers: &[(String, String)],
   body: &[u8],
) -> Observed {
   record_session(url, headers);
   let Some(path) = api_path(url) else {
      return Observed::Now(RequestAction::Pass);
   };
   crate::remote::record(&crate::remote::Trace::Http {
      method,
      path: path.split('?').next().unwrap_or(path),
      bytes: body.len(),
   });
   let matched = matching_request_hooks(method, path);
   if matched.is_empty() {
      return Observed::Now(RequestAction::Pass);
   }
   let (wasm, js) = matched
      .into_iter()
      .partition::<Vec<u64>, _>(|id| *id & crate::wasm::OWNED != 0);
   let verdict = Arc::new(Verdict::default());
   if js.is_empty() {
      verdict.settle(RequestAction::Pass);
   } else if let Some(engine) = crate::engine() {
      engine.intercept_request(&js, method, path, body, &verdict);
   } else {
      verdict.settle(RequestAction::Pass);
   }
   if let Some(js) = verdict.now() {
      return Observed::Now(crate::after_js_hooks(js, &wasm, method, path, body));
   }
   if !verdict.expire_later() {
      return Observed::Now(RequestAction::Drop);
   }
   Observed::Later(Later {
      verdict,
      wasm,
      method: method.to_owned(),
      path: path.to_owned(),
      body: body.to_vec(),
   })
}

#[must_use]
pub fn watch_response(method: &str, url: &str) -> Option<InFlight> {
   let path = api_path(url)?;
   let hooks = matching_response_hooks(method, path);
   (!hooks.is_empty()).then(|| {
      InFlight {
         method: method.to_owned(),
         path: path.to_owned(),
         hooks,
         at: Instant::now(),
         logged: None,
      }
   })
}

#[must_use]
pub fn watch_logged(
   method: &str,
   url: &str,
   headers: &[(String, String)],
   body: &[u8],
   watched: Option<InFlight>,
) -> Option<InFlight> {
   let Some(path) = api_path(url) else {
      return watched;
   };
   let Some(id) = crate::traffic::start(method, path, headers, body) else {
      return watched;
   };
   let mut in_flight = watched.unwrap_or_else(|| {
      InFlight {
         method: method.to_owned(),
         path:   path.to_owned(),
         hooks:  Vec::new(),
         at:     Instant::now(),
         logged: None,
      }
   });
   in_flight.logged = Some(id);
   Some(in_flight)
}

pub fn log_response_headers(in_flight: &InFlight, headers: &[(String, String)]) {
   if let Some(id) = in_flight.logged {
      crate::traffic::response_headers(id, headers);
   }
}

pub fn track_response(id: u64, in_flight: InFlight) {
   let mut tracked = IN_FLIGHT.lock().unwrap_or_else(PoisonError::into_inner);
   if tracked.len() >= 64 {
      tracked.retain(|_, entry| entry.at.elapsed() < Duration::from_secs(60));
   }
   tracked.insert(id, in_flight);
   IN_FLIGHT_COUNT.store(tracked.len(), Ordering::Relaxed);
}

pub fn responses_pending() -> bool {
   IN_FLIGHT_COUNT.load(Ordering::Relaxed) > 0
}

pub fn take_response(id: u64) -> Option<InFlight> {
   if !responses_pending() {
      return None;
   }
   let mut tracked = IN_FLIGHT.lock().unwrap_or_else(PoisonError::into_inner);
   let in_flight = tracked.remove(&id);
   IN_FLIGHT_COUNT.store(tracked.len(), Ordering::Relaxed);
   in_flight
}

#[must_use]
pub fn run_response_hooks(in_flight: InFlight, status: i32, body: Vec<u8>) -> (i32, Vec<u8>) {
   if let Some(id) = in_flight.logged {
      crate::traffic::finish(id, status, &body, in_flight.at.elapsed());
   }
   if in_flight.hooks.is_empty() {
      return (status, body);
   }
   let original = body.clone();
   let (sender, receiver) = mpsc::channel::<(i32, Vec<u8>)>();
   crate::intercept_response(
      in_flight.hooks,
      in_flight.method.clone(),
      in_flight.path.clone(),
      status,
      body,
      sender,
   );
   receiver
      .recv_timeout(Duration::from_secs(4))
      .unwrap_or_else(|_| {
         log::warn!(
            "discord onResponse: {} {} timed out, delivering original",
            in_flight.method,
            in_flight.path
         );
         (status, original)
      })
}

#[derive(Default)]
struct Reply {
   answer: Option<(i32, Vec<u8>)>,
   waker:  Option<Waker>,
}

struct Checking {
   slot:      Arc<Mutex<Reply>>,
   in_flight: Option<InFlight>,
   status:    i32,
   body:      Vec<u8>,
   answer:    Option<(i32, Vec<u8>)>,
}

impl Checking {
   fn run(mut self) {
      if let Some(in_flight) = self.in_flight.take() {
         self.answer = Some(run_response_hooks(in_flight, self.status, self.body.clone()));
      }
   }
}

impl Drop for Checking {
   fn drop(&mut self) {
      let original = (self.status, std::mem::take(&mut self.body));
      let waker = {
         let mut slot = self.slot.lock().unwrap_or_else(PoisonError::into_inner);
         slot.answer = Some(self.answer.take().unwrap_or(original));
         slot.waker.take()
      };
      if let Some(waker) = waker {
         waker.wake();
      }
   }
}

pub struct Checked(Arc<Mutex<Reply>>);

impl Checked {
   #[must_use]
   pub fn poll(&self, waker: &Waker) -> Option<(i32, Vec<u8>)> {
      let mut slot = self.0.lock().unwrap_or_else(PoisonError::into_inner);
      let answer = slot.answer.take();
      if answer.is_none()
         && !slot
            .waker
            .as_ref()
            .is_some_and(|kept| kept.will_wake(waker))
      {
         slot.waker = Some(waker.clone());
      }
      answer
   }
}

#[must_use]
pub fn check_response(in_flight: InFlight, status: i32, body: Vec<u8>) -> Checked {
   let slot = Arc::new(Mutex::new(Reply::default()));
   let checking = Checking {
      slot: Arc::clone(&slot),
      in_flight: Some(in_flight),
      status,
      body,
      answer: None,
   };
   crate::wasm::session::detach(move || checking.run());
   Checked(slot)
}

pub fn session_request(
   account: Account<'_>,
   path: &str,
   headers: Vec<(String, String)>,
) -> Result<(String, Vec<(String, String)>), DiscordError> {
   if !path.starts_with('/') {
      return Err(DiscordError::Path {
         path: path.to_owned(),
      });
   }
   let Session {
      base,
      headers: mut merged,
   } = SESSIONS
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .of(account)
      .cloned()
      .ok_or(DiscordError::NoSession)?;
   merged.retain(|(name, _)| {
      !headers
         .iter()
         .any(|(own, _)| own.eq_ignore_ascii_case(name))
   });
   merged.extend(headers);
   Ok((format!("{base}{path}"), merged))
}

pub struct Authorization {
   pub client_id:     String,
   pub redirect_uri:  String,
   pub scopes:        Vec<String>,
   pub response_type: String,
}

pub fn add_request_hook(
   id: u64,
   plugin: String,
   filter: RequestFilter,
   permissions: Arc<Permissions>,
) {
   let mut hooks = REQUEST_HOOKS.lock().unwrap_or_else(PoisonError::into_inner);
   hooks.push(RequestHook {
      id,
      plugin,
      filter,
      permissions,
      needs: Permission::DiscordWrite,
   });
   REQUEST_HOOK_COUNT.store(hooks.len(), Ordering::Relaxed);
}

pub fn remove_request_hook(id: u64) {
   let mut hooks = REQUEST_HOOKS.lock().unwrap_or_else(PoisonError::into_inner);
   hooks.retain(|hook| hook.id != id);
   REQUEST_HOOK_COUNT.store(hooks.len(), Ordering::Relaxed);
}

pub fn forget_request_hooks(plugin: &str) {
   let mut hooks = REQUEST_HOOKS.lock().unwrap_or_else(PoisonError::into_inner);
   hooks.retain(|hook| hook.plugin != plugin);
   REQUEST_HOOK_COUNT.store(hooks.len(), Ordering::Relaxed);
}

pub fn add_response_hook(
   id: u64,
   plugin: String,
   filter: RequestFilter,
   permissions: Arc<Permissions>,
   needs: Permission,
) {
   let mut hooks = RESPONSE_HOOKS
      .lock()
      .unwrap_or_else(PoisonError::into_inner);
   hooks.push(RequestHook {
      id,
      plugin,
      filter,
      permissions,
      needs,
   });
   RESPONSE_HOOK_COUNT.store(hooks.len(), Ordering::Relaxed);
}

pub fn remove_response_hook(id: u64) {
   let mut hooks = RESPONSE_HOOKS
      .lock()
      .unwrap_or_else(PoisonError::into_inner);
   hooks.retain(|hook| hook.id != id);
   RESPONSE_HOOK_COUNT.store(hooks.len(), Ordering::Relaxed);
}

pub fn forget_response_hooks(plugin: &str) {
   let mut hooks = RESPONSE_HOOKS
      .lock()
      .unwrap_or_else(PoisonError::into_inner);
   hooks.retain(|hook| hook.plugin != plugin);
   RESPONSE_HOOK_COUNT.store(hooks.len(), Ordering::Relaxed);
}

#[must_use]
pub fn matching_request_hooks(method: &str, path: &str) -> Vec<u64> {
   if REQUEST_HOOK_COUNT.load(Ordering::Relaxed) == 0 {
      return Vec::new();
   }
   let hooks = REQUEST_HOOKS.lock().unwrap_or_else(PoisonError::into_inner);
   hooks
      .iter()
      .filter(|hook| hook.matches(method, path))
      .map(|hook| hook.id)
      .collect()
}

#[must_use]
pub fn matching_response_hooks(method: &str, path: &str) -> Vec<u64> {
   if RESPONSE_HOOK_COUNT.load(Ordering::Relaxed) == 0 {
      return Vec::new();
   }
   let hooks = RESPONSE_HOOKS
      .lock()
      .unwrap_or_else(PoisonError::into_inner);
   hooks
      .iter()
      .filter(|hook| hook.matches(method, path))
      .map(|hook| hook.id)
      .collect()
}

#[must_use]
pub fn api_base(url: &str) -> Option<&str> {
   let after = url.find("/api/v")? + "/api/v".len();
   let digits = url[after..]
      .find(|char: char| !char.is_ascii_digit())
      .unwrap_or(url.len() - after);
   (url.starts_with("https://") && digits > 0).then(|| &url[..after + digits])
}

#[must_use]
pub fn api_path(url: &str) -> Option<&str> {
   let base = api_base(url)?;
   let rest = &url[base.len()..];
   rest.starts_with('/').then_some(rest)
}

pub fn send(
   method: &str,
   path: &str,
   headers: Vec<(String, String)>,
   body: Vec<u8>,
) -> Result<Response, DiscordError> {
   crate::platform()
      .ok_or(DiscordError::NotStarted)?
      .discord(method, path, headers, body)
}

pub fn authorize(request: &Authorization) -> Result<String, DiscordError> {
   crate::platform()
      .ok_or(DiscordError::NotStarted)?
      .authorize(request)
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn a_held_request_waits_for_its_verdict() {
      let verdict = Arc::new(Verdict::default());
      let later = Later {
         verdict: Arc::clone(&verdict),
         wasm:    Vec::new(),
         method:  "POST".to_owned(),
         path:    "/channels/1/messages".to_owned(),
         body:    Vec::new(),
      };
      assert!(later.poll(Waker::noop()).is_none());
      verdict.settle(RequestAction::Drop);
      verdict.settle(RequestAction::Pass);
      assert!(matches!(
         later.poll(Waker::noop()),
         Some(RequestAction::Drop)
      ));
   }

   #[test]
   fn a_checked_response_wakes_its_reader_and_keeps_the_original() {
      struct Woken(AtomicUsize);

      impl std::task::Wake for Woken {
         fn wake(self: Arc<Self>) {
            self.0.fetch_add(1, Ordering::AcqRel);
         }
      }

      let slot = Arc::new(Mutex::new(Reply::default()));
      let checked = Checked(Arc::clone(&slot));
      let woken = Arc::new(Woken(AtomicUsize::new(0)));
      let waker = Waker::from(Arc::clone(&woken));
      assert!(checked.poll(&waker).is_none());
      drop(Checking {
         slot,
         in_flight: None,
         status: 200,
         body: b"[]".to_vec(),
         answer: None,
      });
      assert_eq!(woken.0.load(Ordering::Acquire), 1);
      assert_eq!(checked.poll(&waker), Some((200, b"[]".to_vec())));
      assert!(checked.poll(&waker).is_none());
   }

   const BASE: &str = "https://discord.com/api/v9";

   fn headers(credential: &str) -> Vec<(String, String)> {
      vec![
         ("Authorization".to_owned(), credential.to_owned()),
         ("x-super-properties".to_owned(), "props".to_owned()),
      ]
   }

   fn sessions(credentials: &[&str]) -> Mutex<Sessions> {
      let mut sessions = Sessions::default();
      for credential in credentials {
         assert!(sessions.record(BASE, headers(credential)));
      }
      Mutex::new(sessions)
   }

   fn credential(session: Option<&Session>) -> Option<&str> {
      session.and_then(Session::authorization)
   }

   #[test]
   fn each_account_gets_its_own_session_whoever_spoke_last() {
      let sessions = sessions(&["a-1", "b-1"]);
      let sessions = sessions.lock().unwrap();
      let first = |credential: &str| credential == "a-1";
      let second = |credential: &str| credential == "b-1";
      assert_eq!(
         credential(sessions.of(Account::Holding(&first))),
         Some("a-1")
      );
      assert_eq!(
         credential(sessions.of(Account::Holding(&second))),
         Some("b-1")
      );
      assert_eq!(credential(sessions.of(Account::Latest)), Some("b-1"));
   }

   #[test]
   fn the_account_on_screen_gets_its_session_while_another_spoke_last() {
      use base64::{
         Engine,
         engine::general_purpose::STANDARD_NO_PAD,
      };
      let token = |user: u64| format!("{}.x.y", STANDARD_NO_PAD.encode(user.to_string()));
      let (shown, hidden) = (1_097_467_242_263_879_770_u64, 1_188_912_110_340_681_788_u64);
      let (shown_token, hidden_token) = (token(shown), token(hidden));
      let sessions = sessions(&[&shown_token, &hidden_token]);
      let sessions = sessions.lock().unwrap();
      let on_screen = |credential: &str| token_of(credential, shown);
      assert_eq!(credential(sessions.of(Account::Latest)), Some(hidden_token.as_str()));
      assert_eq!(
         credential(sessions.of(Account::Holding(&on_screen))),
         Some(shown_token.as_str())
      );
      let switched = |credential: &str| token_of(credential, hidden);
      assert_eq!(
         credential(sessions.of(Account::Holding(&switched))),
         Some(hidden_token.as_str())
      );
   }

   #[test]
   fn an_account_without_a_session_never_borrows_another() {
      let sessions = sessions(&["b-1"]);
      let first = |credential: &str| credential == "a-1";
      assert!(
         sessions
            .lock()
            .unwrap()
            .of(Account::Holding(&first))
            .is_none()
      );
      assert!(Sessions::default().latest().is_none());
      sessions.lock().unwrap().record(BASE, headers("a-1"));
      let sessions = sessions.lock().unwrap();
      assert_eq!(
         credential(sessions.of(Account::Holding(&first))),
         Some("a-1")
      );
   }

   #[test]
   fn a_new_credential_for_the_same_account_takes_over() {
      let sessions = sessions(&["a-1"]);
      sessions.lock().unwrap().record(BASE, headers("a-2"));
      let sessions = sessions.lock().unwrap();
      let first = |credential: &str| credential == "a-2";
      assert_eq!(
         credential(sessions.of(Account::Holding(&first))),
         Some("a-2")
      );
   }

   #[test]
   fn requests_without_a_credential_keep_no_session() {
      let mut sessions = Sessions::default();
      assert!(!sessions.record(BASE, vec![(
         "x-super-properties".to_owned(),
         "p".to_owned()
      )]));
      assert!(sessions.latest().is_none());
      for at in 0..=MAX_SESSIONS {
         sessions.record(BASE, headers(&format!("a-{at}")));
      }
      assert_eq!(sessions.list.len(), MAX_SESSIONS);
      assert_eq!(sessions.list[0].authorization(), Some("a-1"));
   }

   #[test]
   fn parses_api_base_and_path() {
      assert_eq!(
         api_base("https://discord.com/api/v9/users/@me/badges"),
         Some("https://discord.com/api/v9")
      );
      assert_eq!(
         api_path("https://discord.com/api/v9/users/@me/badges"),
         Some("/users/@me/badges")
      );
      assert_eq!(api_path("https://example.com/users/1/badges"), None);
   }

   #[test]
   fn matches_request_filter() {
      let filter = RequestFilter {
         method:        Some("GET".to_owned()),
         path_prefix:   Some("/users/".to_owned()),
         path_suffix:   Some("/badges".to_owned()),
         path_includes: None,
      };
      assert!(filter.matches("get", "/users/@me/badges?with_hidden=true"));
      assert!(!filter.matches("POST", "/users/@me/badges"));
      assert!(!filter.matches("GET", "/users/@me/profile"));
   }
}
