use std::{
   collections::BTreeMap,
   ffi::c_void,
   sync::{
      Mutex,
      atomic::{
         AtomicUsize,
         Ordering,
      },
   },
   task::{
      Context,
      Waker,
   },
   time::Duration,
};

use phoenix_hook::image::Image;
use phoenix_runtime::{
   account,
   store,
};
use phoenix_sigs::locate::commands::{
   Commands,
   make_client,
};
use serde::Deserialize;

#[cfg(any(x86_desktop, target_os = "macos"))]
use crate::redraw::{
   self,
   Target,
};
use crate::{
   account_in_front,
   detour::Original,
   discord::memory::{
      Boxed,
      Object,
      ObjectTable,
   },
   gpui::Make2,
   host::{
      Heap,
      Parts,
      peek,
      words_at,
   },
   located::{
      self,
      LazyMap,
   },
   os,
   switches::locked,
   threads,
};

#[repr(C)]
struct FutureTable {
   object: ObjectTable,
   poll:   unsafe fn(*mut c_void, *mut Context<'_>) -> Parts,
}

const STILL_WAITING: usize = usize::MAX;

#[repr(C)]
#[derive(Clone, Copy)]
struct NewClient {
   failed: usize,
   client: usize,
}

type PickRunnerCall = unsafe fn(*const usize, *const u8, usize) -> Object;
type PendingReplyCall = Make2<u8, *const usize, u64>;
type ClientNewCall = unsafe fn(*mut u8, *mut c_void) -> NewClient;

static RUNNER: Original<PickRunnerCall> = Original::new();
static PENDING_REPLY: Original<PendingReplyCall> = Original::new();
static MAKE_CLIENT: Original<ClientNewCall> = Original::new();

static CLIENTS: Mutex<Vec<usize>> = Mutex::new(Vec::new());
static USERS: Mutex<BTreeMap<usize, String>> = Mutex::new(BTreeMap::new());
static ON_SCREEN: AtomicUsize = AtomicUsize::new(0);

const PATIENCE: Duration = Duration::from_secs(30);
const PAUSE: Duration = Duration::from_millis(250);
const CLIENT_BYTES: usize = 0x800;
const LONGEST_CREDENTIAL: usize = 0x400;

#[derive(Debug)]
pub enum Error {
   Unavailable,
   Pending,
   Reply,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Front {
   User(String),
   NotReady,
   Unknown(&'static str),
}

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
   match located::COMMANDS.get(ix) {
      Ok(found) => use_runner(image, &found),
      Err(err) if err.contains("no JSON command dispatcher") => log::info!("commands: {err}"),
      Err(err) => log::warn!("commands: {err}, plugins fall back to the UI"),
   }
   match located::get("commands::make_client", || make_client(ix)) {
      Ok(poll) => unsafe {
         MAKE_CLIENT.at_entry(
            image,
            poll,
            client_made,
            "commands: can't follow the start of a client",
         );
      },
      Err(err) => log::warn!("commands: {err}, the client comes from the chat bar"),
   }
}

fn use_runner(image: &Image<'static>, found: &Commands) {
   RUNNER.point_at(found.runner);
   log::info!("commands: runner @ {:#x}", found.runner);
   let Some(getter) = found.pending_get else {
      return log::warn!(
         "commands: no pending reply getter, the newest account's client runs them"
      );
   };
   let what = "commands: pending reply hook failed";
   unsafe { PENDING_REPLY.at_builder(image, getter, pending_reply, what) };
}

unsafe fn client_made(future: *mut u8, cx: *mut c_void) -> NewClient {
   let made = unsafe { (MAKE_CLIENT.function())(future, cx) };
   if let NewClient {
      failed: 0,
      client: client @ 1..,
   } = made
   {
      keep(client);
      log::info!("commands: Discord's client is up");
   }
   made
}

unsafe extern "C" fn pending_reply(out: *mut u8, client: *const usize, channel: u64) -> *mut u8 {
   if let Some(&arc) = unsafe { client.as_ref() }
      && arc != 0
   {
      chat_bar_uses(arc, channel);
   }
   unsafe { (PENDING_REPLY.function())(out, client, channel) }
}

fn chat_bar_uses(arc: usize, channel: u64) {
   if ON_SCREEN.load(Ordering::Relaxed) != arc {
      keep(arc);
      ON_SCREEN.store(arc, Ordering::Release);
      log::debug!("commands: the account on screen's client took over");
      account::wake_up_now();
   }
   #[cfg(any(x86_desktop, target_os = "macos"))]
   if let Some(view) = crate::composer::active_view() {
      let target = Target::Composer {
         client: arc,
         channel,
      };
      redraw::register(target, view);
   }
   #[cfg(not(any(x86_desktop, target_os = "macos")))]
   let _ = channel;
}

fn keep(arc: usize) {
   let mut clients = locked(&CLIENTS);
   if !clients.contains(&arc) {
      let strong = std::ptr::with_exposed_provenance::<AtomicUsize>(arc);
      unsafe { (*strong).fetch_add(1, Ordering::Relaxed) };
      clients.push(arc);
   }
}

fn kept() -> Vec<usize> {
   locked(&CLIENTS).clone()
}

pub fn clients_kept() -> bool {
   MAKE_CLIENT.is_hooked() || PENDING_REPLY.is_hooked()
}

fn main_account() -> Option<String> {
   store::main_account(&phoenix_runtime::state()?.folder_for_files())
}

#[cfg(any(windows, target_os = "linux"))]
fn likely_users() -> impl Iterator<Item = u64> {
   let main = main_account().and_then(|user| user.parse().ok());
   account::person_signed_in().into_iter().chain(main)
}

fn client() -> Option<usize> {
   let kept = kept();
   client_in_front(&kept)
      .or_else(|| Some(ON_SCREEN.load(Ordering::Acquire)).filter(|&arc| arc != 0))
      .or_else(|| kept.last().copied())
}

fn client_in_front(kept: &[usize]) -> Option<usize> {
   let on_screen = account_in_front::user()
      .and_then(|user| kept.iter().copied().find(|&arc| holds_user(arc, user)));
   on_screen.or_else(|| client_of(kept, &main_account()?))
}

fn client_of(kept: &[usize], user: &str) -> Option<usize> {
   let whose = |person_in: &dyn Fn(usize) -> Option<String>| {
      let belongs = |&arc: &usize| person_in(arc).as_deref() == Some(user);
      kept.iter().copied().find(belongs)
   };
   whose(&known_user).or_else(|| whose(&person_in))
}

fn known_user(arc: usize) -> Option<String> {
   locked(&USERS).get(&arc).cloned()
}

fn person_in(arc: usize) -> Option<String> {
   known_user(arc).or_else(|| {
      let user = ask_for_user(arc)?;
      locked(&USERS).insert(arc, user.clone());
      Some(user)
   })
}

fn ask_for_user(arc: usize) -> Option<String> {
   let reply = run_on(arc, r#"{"type":"get_state"}"#).ok()?;
   let state = serde_json::from_str::<serde_json::Value>(&reply).ok()?;
   Some(state.pointer("/ok/user/id")?.as_str()?.to_owned())
}

pub fn front() -> Front {
   if !RUNNER.is_hooked() {
      return Front::Unknown("the command runner is not located");
   }
   if !clients_kept() {
      return Front::Unknown("neither Client::new nor the chat bar's client is hooked");
   }
   match client().map(person_in) {
      None => Front::NotReady,
      Some(Some(user)) => Front::User(user),
      Some(None) => Front::Unknown("the client's get_state names no user"),
   }
}

#[cfg(any(windows, target_os = "linux"))]
pub fn client_handles() -> Vec<usize> {
   let kept = kept();
   let named = likely_users().flat_map(|user| {
      let holders = kept.iter().copied();
      holders.filter(move |&arc| holds_user(arc, user))
   });
   let mut handles = Vec::with_capacity(kept.len());
   for arc in named.chain(kept.iter().rev().copied()) {
      if !handles.contains(&arc) {
         handles.push(arc);
      }
   }
   handles
}

const fn counted([strong, weak]: [usize; 2]) -> bool {
   let most = u32::MAX as usize;
   strong > 0 && strong <= most && weak > 0 && weak <= most
}

#[cfg(any(windows, target_os = "linux"))]
pub fn alive(arc: usize) -> bool {
   peek(arc).is_some_and(counted)
}

#[cfg(any(windows, target_os = "linux"))]
pub fn live_clients() -> Vec<usize> {
   let mut handles = client_handles();
   handles.retain(|&arc| alive(arc));
   handles
}

#[cfg(any(windows, target_os = "linux"))]
pub fn user_in(arc: usize) -> Option<u64> {
   likely_users().find(|&user| holds_user(arc, user))
}

pub fn holds_user(arc: usize, user: u64) -> bool {
   !login_inside(arc, user).is_empty()
}

pub fn login_from(user: &str) -> Vec<Vec<u8>> {
   user.parse().map_or_else(
      |_| Vec::new(),
      |user| {
         let held = kept().into_iter().map(|arc| login_inside(arc, user));
         held.flatten().collect()
      },
   )
}

pub fn login_inside(arc: usize, user: u64) -> Vec<Vec<u8>> {
   let Some(client) = os::copy_from_process(arc, CLIENT_BYTES) else {
      return Vec::new();
   };
   let words = client.as_chunks::<8>().0;
   let beside_the_user = words
      .iter()
      .zip(words.iter().skip(1))
      .filter(|(_, next)| u64::from_le_bytes(**next) == user);
   beside_the_user
      .filter_map(|(word, _)| shared_text(usize::from_le_bytes(*word)))
      .collect()
}

fn shared_text(address: usize) -> Option<Vec<u8>> {
   let address = Some(address).filter(|&address| address != 0 && address.is_multiple_of(8))?;
   let [strong, weak, cap, ptr, len] = peek(address)?;
   let is_text =
      counted([strong, weak]) && ptr != 0 && (1..=cap.min(LONGEST_CREDENTIAL)).contains(&len);
   let bytes = is_text.then(|| os::copy_from_process(ptr, len))??;
   (bytes.len() == len).then_some(bytes)
}

pub fn run(request: &str) -> Result<String, Error> {
   let arc = client_soon().ok_or(Error::Unavailable)?;
   run_on(arc, request).inspect(|reply| {
      let channel = replied_in(request, reply);
      #[cfg(any(x86_desktop, target_os = "macos"))]
      if let Some(channel) = channel {
         let client = arc;
         redraw::redraw_somehow(&[Target::Composer { client, channel }]);
      }
      #[cfg(not(any(x86_desktop, target_os = "macos")))]
      if channel.is_some() {
         crate::accessories::redraw_all_windows();
      }
   })
}

fn client_soon() -> Option<usize> {
   RUNNER.known()?;
   threads::wait_for(PATIENCE, PAUSE, client)
}

fn run_on(arc: usize, request: &str) -> Result<String, Error> {
   let runner = RUNNER.known().ok_or(Error::Unavailable)?;
   let future = Boxed(unsafe { runner(&raw const arc, request.as_ptr(), request.len()) });
   let Object { data, table } = future.0;
   if data.is_null() || table.is_null() {
      return Err(Error::Unavailable);
   }
   let answer = unsafe {
      let poll = (*table.cast::<FutureTable>()).poll;
      poll(data, &mut Context::from_waker(Waker::noop()))
   };
   drop(future);
   if answer.cap == STILL_WAITING {
      return Err(Error::Pending);
   }
   let text = match answer.ptr.min(answer.len) {
      0 => Some(String::new()),
      _ => unsafe { words_at(answer.start(), answer.len) }.map(str::to_owned),
   };
   if let Some(heap) = Heap::discord() {
      unsafe { heap.free_text(answer) };
   }
   text.ok_or(Error::Reply)
}

#[derive(Deserialize)]
struct Request {
   #[serde(rename = "type")]
   kind:       String,
   channel_id: ChannelId,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum ChannelId {
   Number(u64),
   Text(String),
}

impl ChannelId {
   fn number(self) -> Option<u64> {
      match self {
         Self::Number(id) => Some(id),
         Self::Text(id) if id.starts_with('+') => None,
         Self::Text(id) => id.parse().ok(),
      }
   }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Success {
   #[serde(rename = "ok")]
   _answer: serde_json::Value,
}

fn replied_in(request: &str, reply: &str) -> Option<u64> {
   let request = serde_json::from_str::<Request>(request).ok()?;
   let succeeded =
      reply.trim_start().starts_with('{') && serde_json::from_str::<Success>(reply).is_ok();
   if request.kind != "set_pending_reply" || !succeeded {
      return None;
   }
   request.channel_id.number()
}

pub fn reply(message: u64) -> bool {
   let Some(shown) = crate::known_message::shown(message) else {
      return false;
   };
   let mention = !shown.own;
   let request = serde_json::json!({
      "channel_id": shown.channel.to_string(),
      "reply": {
         "message_id": message.to_string(),
         "author_id": shown.author.to_string(),
         "should_mention": mention,
         "show_mention_toggle": mention,
         "swiped": false,
      },
   });
   match phoenix_runtime::discord::command("set_pending_reply", &request.to_string()) {
      Ok(_) => true,
      Err(err) => {
         log::warn!("commands: {err}");
         false
      },
   }
}

#[cfg(test)]
mod tests {
   use std::sync::Arc;

   use super::*;

   const REPLY: &str =
      r#"{"type":"set_pending_reply","channel_id":"9007199254740993","reply":null}"#;
   const DONE: &str = r#"{"ok":null}"#;

   fn set_to_channel(channel: &str) -> String {
      format!(r#"{{"type":"set_pending_reply","channel_id":{channel}}}"#)
   }

   #[test]
   fn only_the_text_right_before_the_user_counts() {
      let text = Arc::new("a-1".to_owned());
      let shared = Arc::as_ptr(&text).expose_provenance() - 2 * size_of::<usize>();
      let mut client = vec![0_usize; CLIENT_BYTES / size_of::<usize>()];
      client[..5].copy_from_slice(&[7, shared, 42, shared, 43]);
      let arc = client.as_ptr().expose_provenance();
      for (user, held) in [(42, true), (43, true), (7, false), (1, false)] {
         let expected = if held { vec![b"a-1".to_vec()] } else { vec![] };
         assert_eq!(login_inside(arc, user), expected, "{user}");
         assert_eq!(holds_user(arc, user), held);
      }
   }

   #[test]
   fn reference_counts_have_to_be_plausible() {
      assert!(counted([1, 1]));
      assert!(!counted([0, 1]));
      assert!(!counted([1, 0]));
      assert!(!counted([1 << 32, 1]));
      assert!(!counted([1, usize::MAX]));
   }

   #[test]
   fn a_set_reply_names_its_channel() {
      assert_eq!(replied_in(REPLY, DONE), Some(9_007_199_254_740_993));
      let largest = set_to_channel("18446744073709551615");
      let answer = r#" {"ok":{"updated":true}} "#;
      assert_eq!(replied_in(&largest, answer), Some(u64::MAX));
   }

   #[test]
   fn other_requests_and_odd_channels_draw_nothing() {
      for channel in [
         r#""+1""#,
         "-1",
         "1.0",
         r#""""#,
         r#""18446744073709551616""#,
         r#""1","channel_id":"2""#,
      ] {
         assert_eq!(
            replied_in(&set_to_channel(channel), DONE),
            None,
            "{channel}"
         );
      }
      for request in [
         r#"{"type":"get_pending_reply","channel_id":"1"}"#,
         r#"{"type":"set_pending_reply"}"#,
      ] {
         assert_eq!(replied_in(request, DONE), None, "{request}");
      }
   }

   #[test]
   fn a_failed_or_broken_answer_draws_nothing() {
      for answer in [
         "{}",
         "null",
         "[null]",
         r#"{"ok":}"#,
         r#"{"ok":1e400}"#,
         r#"{"ok":null}false"#,
         r#"{"ok":null,"ok":null}"#,
         r#"{"ok":null,"error":"failed"}"#,
         r#"{"error":"failed"}"#,
      ] {
         assert_eq!(replied_in(REPLY, answer), None, "{answer}");
      }
   }
}
