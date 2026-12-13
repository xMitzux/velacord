use std::sync::{
   Mutex,
   OnceLock,
   PoisonError,
};

use phoenix_runtime::StreamRefusal;
use phoenix_sigs::locate::go_live;

use crate::discord::{
   RawVec,
   host_allocator,
};

type StartFn = unsafe extern "C" fn(*mut u8, *const usize, *mut RawVec) -> *mut u8;
type StopFn = unsafe extern "C" fn(*const usize, *const u8, usize);

const STARTED: u32 = u32::MAX;
const MOST_KEY: usize = 128;
const MOST_SOURCE: usize = 64;
const MOST_REASON: usize = 512;
const MESSAGE: u32 = 7;

#[repr(C, align(16))]
struct Answer([u8; 0x100]);

struct Calls {
   start: StartFn,
   stop:  StopFn,
}

static CALLS: OnceLock<Calls> = OnceLock::new();
static TURN: Mutex<()> = Mutex::new(());
static CLIENT: Mutex<Option<usize>> = Mutex::new(None);

pub fn install(ix: &crate::located::LazyIndex<'_>) {
   let found = match crate::located::get("go_live::go_live", || go_live::go_live(ix)) {
      Ok(found) => found,
      Err(err) => {
         log::warn!("go live: {err}, text streams stay off");
         return;
      },
   };
   let calls = unsafe {
      Calls {
         start: std::mem::transmute::<usize, StartFn>(found.start),
         stop:  std::mem::transmute::<usize, StopFn>(found.stop),
      }
   };
   if CALLS.set(calls).is_ok() {
      log::info!(
         "go live: start @ {:#x}, stop @ {:#x}",
         found.start,
         found.stop
      );
   }
}

pub fn ready() -> bool {
   CALLS.get().is_some() && host_allocator().0.is_some()
}

fn alive(arc: usize) -> bool {
   let Some(header) = phoenix_hook::x86::read_memory(arc, 16).filter(|bytes| bytes.len() == 16) else {
      return false;
   };
   let strong = header[..8].try_into().map_or(0, usize::from_le_bytes);
   let weak = header[8..].try_into().map_or(0, usize::from_le_bytes);
   (1..=u32::MAX as usize).contains(&strong) && (1..=u32::MAX as usize).contains(&weak)
}

pub fn clients() -> Vec<usize> {
   crate::client_commands::client_handles()
      .into_iter()
      .filter(|&arc| alive(arc))
      .collect()
}

fn word(answer: &Answer, at: usize) -> usize {
   answer.0[at..at + 8].try_into().map_or(0, usize::from_le_bytes)
}

fn reason(answer: &Answer) -> String {
   let (cap, ptr, len) = (word(answer, 8), word(answer, 16), word(answer, 24));
   if ptr == 0 || len == 0 || len > cap || len > MOST_REASON {
      return "no reason given".to_owned();
   }
   phoenix_hook::x86::read_memory(ptr, len)
      .filter(|bytes| bytes.len() == len)
      .map_or_else(|| "no reason given".to_owned(), |bytes| String::from_utf8_lossy(&bytes).into_owned())
}

fn variant(tag: u32) -> &'static str {
   match tag {
      MESSAGE => "an error with a message",
      _ => "an error without a known name",
   }
}

pub fn start(window: isize) -> Result<(), StreamRefusal> {
   let calls = CALLS.get().ok_or(StreamRefusal::Unavailable)?;
   let (Some(alloc), _) = host_allocator() else {
      return Err(StreamRefusal::Unavailable);
   };
   let clients = clients();
   if clients.is_empty() {
      log::warn!("go live: no account client yet");
      return Err(StreamRefusal::Unavailable);
   }
   let source = format!("window:{}", window.cast_unsigned());
   if source.len() > MOST_SOURCE {
      return Err(StreamRefusal::NoWindow);
   }
   for arc in clients {
      let bytes = source.as_bytes();
      let ptr = unsafe { alloc(bytes.len(), 1) };
      if ptr.is_null() {
         return Err(StreamRefusal::Unavailable);
      }
      unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len()) };
      let mut owned = RawVec {
         cap: bytes.len(),
         ptr,
         len: bytes.len(),
      };
      let handle = arc;
      let mut answer = Answer([0; 0x100]);
      let turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
      unsafe { (calls.start)(answer.0.as_mut_ptr(), &raw const handle, &raw mut owned) };
      drop(turn);
      let user = crate::client_commands::user_in(arc).map_or_else(|| "an unknown account".to_owned(), |user| user.to_string());
      let tag = answer.0[..4].try_into().map_or(0, u32::from_le_bytes);
      if tag == STARTED {
         log::info!("go live: Discord started the text stream on {user}'s client");
         CLIENT.lock().unwrap_or_else(PoisonError::into_inner).replace(arc);
         return Ok(());
      }
      log::warn!(
         "go live: {user}'s client did not start the text stream: {} ({tag}): {}",
         variant(tag),
         reason(&answer)
      );
   }
   Err(StreamRefusal::Refused)
}

fn plain_key(key: &str) -> bool {
   (1..=MOST_KEY).contains(&key.len())
      && key.contains(':')
      && key
         .bytes()
         .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b':')
}

pub fn stop(key: &str) {
   let Some(calls) = CALLS.get() else {
      return;
   };
   if !plain_key(key) {
      log::warn!("go live: not a stream key, nothing stopped");
      return;
   }
   let Some(arc) = CLIENT
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .filter(|&arc| alive(arc))
      .or_else(|| clients().first().copied())
   else {
      return;
   };
   let handle = arc;
   let turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
   unsafe { (calls.stop)(&raw const handle, key.as_ptr(), key.len()) };
   drop(turn);
   log::info!("go live: asked Discord to end the text stream");
}

#[cfg(test)]
mod tests {
   use super::plain_key;

   #[test]
   fn only_stream_keys_reach_discord() {
      assert!(plain_key("guild:1:2:3"));
      assert!(plain_key("call:2:3"));
      assert!(!plain_key(""));
      assert!(!plain_key("guild"));
      assert!(!plain_key("guild:1:2:3\0"));
      assert!(!plain_key("Guild:1"));
      assert!(!plain_key(&format!("call:{}", "1".repeat(200))));
   }
}
