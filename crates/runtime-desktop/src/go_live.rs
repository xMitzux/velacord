use std::sync::{
   Mutex,
   OnceLock,
   PoisonError,
};

use phoenix_runtime::StreamRefusal;
use phoenix_sigs::locate::go_live;

use crate::{
   client_commands::{
      alive,
      live_clients,
   },
   detour::function_at,
   discord::{
      VecParts,
      allocator_of_discord,
   },
   located::{
      self,
      LazyMap,
      OrWarn as _,
   },
};

type StartCall = unsafe extern "C" fn(*mut u8, *const usize, *mut VecParts) -> *mut u8;
type StopCall = unsafe extern "C" fn(*const usize, *const u8, usize);

const STARTED: u32 = u32::MAX;
const MOST_KEY: usize = 128;
const MOST_SOURCE: usize = 64;
const MOST_REASON: usize = 512;
const MESSAGE: u32 = 7;

#[repr(C, align(16))]
struct Answer([u8; 0x100]);

struct Calls {
   start: StartCall,
   stop:  StopCall,
}

static CALLS: OnceLock<Calls> = OnceLock::new();
static TURN: Mutex<()> = Mutex::new(());
static CLIENT: Mutex<Option<usize>> = Mutex::new(None);

pub fn install(ix: &LazyMap<'_>) {
   let found = located::get("go_live::start_and_end", || go_live::go_live(ix));
   if let Some(found) = found.or_warn("go live", "plugins can't start streams") {
      let (start, stop) = (found.start, found.stop);
      CALLS.get_or_init(|| {
         log::info!("streams: begin at {start:#x}, end at {stop:#x}");
         Calls {
            start: function_at(start),
            stop:  function_at(stop),
         }
      });
   }
}

pub fn ready() -> bool {
   CALLS.get().is_some() && allocator_of_discord().0.is_some()
}

fn word(answer: &Answer, at: usize) -> usize {
   answer.0[at..at + 8]
      .try_into()
      .map_or(0, usize::from_le_bytes)
}

fn reason(answer: &Answer) -> String {
   let (cap, ptr, len) = (word(answer, 8), word(answer, 16), word(answer, 24));
   if ptr == 0 || len == 0 || len > cap || len > MOST_REASON {
      return "no reason given".to_owned();
   }
   phoenix_hook::x86::copy_from_process(ptr, len)
      .filter(|bytes| bytes.len() == len)
      .map_or_else(
         || "no reason given".to_owned(),
         |bytes| String::from_utf8_lossy(&bytes).into_owned(),
      )
}

fn variant(tag: u32) -> &'static str {
   match tag {
      MESSAGE => "an error with a message",
      _ => "an error without a known name",
   }
}

pub fn start(source: &str) -> Result<(), StreamRefusal> {
   let calls = CALLS.get().ok_or(StreamRefusal::Unavailable)?;
   let (Some(alloc), _) = allocator_of_discord() else {
      return Err(StreamRefusal::Unavailable);
   };
   let clients = live_clients();
   if clients.is_empty() {
      log::warn!("go live: no account client yet");
      return Err(StreamRefusal::Unavailable);
   }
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
      let mut owned = VecParts {
         cap: bytes.len(),
         ptr,
         len: bytes.len(),
      };
      let handle = arc;
      let mut answer = Answer([0; 0x100]);
      let turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
      unsafe { (calls.start)(answer.0.as_mut_ptr(), &raw const handle, &raw mut owned) };
      drop(turn);
      let user = crate::client_commands::user_in(arc)
         .map_or_else(|| "an unknown account".to_owned(), |user| user.to_string());
      let tag = answer.0[..4].try_into().map_or(0, u32::from_le_bytes);
      if tag == STARTED {
         log::info!("go live: Discord started the stream on {user}'s client");
         CLIENT
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .replace(arc);
         return Ok(());
      }
      log::warn!(
         "go live: {user}'s client did not start the stream: {} ({tag}): {}",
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
      .or_else(|| live_clients().first().copied())
   else {
      return;
   };
   let handle = arc;
   let turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
   unsafe { (calls.stop)(&raw const handle, key.as_ptr(), key.len()) };
   drop(turn);
   log::info!("go live: asked Discord to end the stream");
}

#[cfg(test)]
mod tests {
   use super::{
      MOST_KEY,
      plain_key,
   };

   #[test]
   fn a_key_is_words_and_numbers_with_colons() {
      let of = |len: usize| format!("call:{}", "7".repeat(len - 5));
      let (longest, too_long) = (of(MOST_KEY), of(MOST_KEY + 1));
      let good = ["call:305:9", "guild:81:642:9", &longest];
      let bad = [
         "",
         "call",
         "CALL:5",
         "call:5\0",
         "call:3 5",
         "guild:\u{e9}:1",
         &too_long,
      ];
      assert_eq!(good.into_iter().find(|key| !plain_key(key)), None);
      assert_eq!(bad.into_iter().find(|key| plain_key(key)), None);
   }
}
