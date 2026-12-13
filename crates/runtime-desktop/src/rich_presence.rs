use std::{
   collections::BTreeMap,
   ffi::c_void,
   ptr,
   sync::{
      Mutex,
      PoisonError,
      atomic::{
         AtomicU64,
         Ordering,
      },
   },
   thread,
   time::{
      Duration,
      Instant,
   },
};

use phoenix_runtime::PresenceRefusal;
use serde_json::{
   Value as Json,
   json,
};

const PIPES: u32 = 10;
const ANSWER_WAIT: Duration = Duration::from_secs(10);
const FRAME_MAX: usize = 64 << 10;
const OP_HANDSHAKE: u32 = 0;
const OP_FRAME: u32 = 1;
const OP_CLOSE: u32 = 2;
const OP_PING: u32 = 3;
const OP_PONG: u32 = 4;

const GENERIC_READ: u32 = 0x8000_0000;
const GENERIC_WRITE: u32 = 0x4000_0000;
const OPEN_EXISTING: u32 = 3;
const INVALID_HANDLE: isize = -1;

#[link(name = "kernel32")]
unsafe extern "system" {
   fn CreateFileW(
      name: *const u16,
      access: u32,
      share: u32,
      security: *const c_void,
      disposition: u32,
      flags: u32,
      template: isize,
   ) -> isize;
   fn CloseHandle(handle: isize) -> i32;
   fn ReadFile(handle: isize, buf: *mut u8, len: u32, read: *mut u32, overlapped: *mut c_void) -> i32;
   fn WriteFile(
      handle: isize,
      buf: *const u8,
      len: u32,
      written: *mut u32,
      overlapped: *mut c_void,
   ) -> i32;
   fn PeekNamedPipe(
      handle: isize,
      buf: *mut u8,
      len: u32,
      read: *mut u32,
      available: *mut u32,
      left: *mut u32,
   ) -> i32;
   fn GetNamedPipeServerProcessId(handle: isize, pid: *mut u32) -> i32;
}

struct Pipe(isize);

impl Drop for Pipe {
   fn drop(&mut self) {
      unsafe { CloseHandle(self.0) };
   }
}

impl Pipe {
   fn ours() -> Option<Self> {
      let me = std::process::id();
      (0..PIPES).find_map(|slot| {
         let name = format!(r"\\.\pipe\discord-ipc-{slot}")
            .encode_utf16()
            .chain(Some(0))
            .collect::<Vec<_>>();
         let handle = unsafe {
            CreateFileW(
               name.as_ptr(),
               GENERIC_READ | GENERIC_WRITE,
               0,
               ptr::null(),
               OPEN_EXISTING,
               0,
               0,
            )
         };
         if handle == INVALID_HANDLE || handle == 0 {
            return None;
         }
         let pipe = Self(handle);
         let mut server = 0;
         let known = unsafe { GetNamedPipeServerProcessId(handle, &raw mut server) } != 0;
         (known && server == me).then_some(pipe)
      })
   }

   fn write_all(&self, bytes: &[u8]) -> bool {
      let mut at = 0;
      while at < bytes.len() {
         let rest = &bytes[at..];
         let mut written = 0;
         let ok = unsafe {
            WriteFile(
               self.0,
               rest.as_ptr(),
               u32::try_from(rest.len()).unwrap_or(u32::MAX),
               &raw mut written,
               ptr::null_mut(),
            )
         };
         if ok == 0 || written == 0 {
            return false;
         }
         at += written as usize;
      }
      true
   }

   fn available(&self) -> Option<usize> {
      let mut available = 0;
      let ok = unsafe {
         PeekNamedPipe(
            self.0,
            ptr::null_mut(),
            0,
            ptr::null_mut(),
            &raw mut available,
            ptr::null_mut(),
         )
      };
      (ok != 0).then_some(available as usize)
   }

   fn read_exact(&self, out: &mut [u8], deadline: Instant) -> bool {
      let mut at = 0;
      while at < out.len() {
         match self.available() {
            None => return false,
            Some(0) => {
               if Instant::now() >= deadline {
                  return false;
               }
               thread::sleep(Duration::from_millis(15));
               continue;
            },
            Some(_) => {},
         }
         let rest = &mut out[at..];
         let mut read = 0;
         let ok = unsafe {
            ReadFile(
               self.0,
               rest.as_mut_ptr(),
               u32::try_from(rest.len()).unwrap_or(u32::MAX),
               &raw mut read,
               ptr::null_mut(),
            )
         };
         if ok == 0 || read == 0 {
            return false;
         }
         at += read as usize;
      }
      true
   }

   fn send(&self, op: u32, body: &Json) -> bool {
      self.write_all(&frame(op, body))
   }

   fn receive(&self, deadline: Instant) -> Option<(u32, Json)> {
      let mut head = [0_u8; 8];
      if !self.read_exact(&mut head, deadline) {
         return None;
      }
      let (op, len) = unframe_head(head)?;
      let mut body = vec![0_u8; len];
      if !self.read_exact(&mut body, deadline) {
         return None;
      }
      Some((op, serde_json::from_slice(&body).unwrap_or(Json::Null)))
   }

   fn answer(&self, nonce: Option<&str>, deadline: Instant) -> Option<Json> {
      loop {
         let (op, body) = self.receive(deadline)?;
         match op {
            OP_PING => {
               self.send(OP_PONG, &body);
            },
            OP_CLOSE => return Some(json!({ "evt": "ERROR", "data": body })),
            OP_FRAME if nonce.is_none() || body["nonce"].as_str() == nonce => return Some(body),
            _ => {},
         }
      }
   }

   fn drain(&self) {
      while self.available().is_some_and(|waiting| waiting > 0) {
         if self.receive(Instant::now() + Duration::from_millis(200)).is_none() {
            return;
         }
      }
   }
}

fn frame(op: u32, body: &Json) -> Vec<u8> {
   let body = body.to_string();
   let mut out = Vec::with_capacity(body.len() + 8);
   out.extend_from_slice(&op.to_le_bytes());
   out.extend_from_slice(&u32::try_from(body.len()).unwrap_or(u32::MAX).to_le_bytes());
   out.extend_from_slice(body.as_bytes());
   out
}

fn unframe_head(head: [u8; 8]) -> Option<(u32, usize)> {
   let op = u32::from_le_bytes([head[0], head[1], head[2], head[3]]);
   let len = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
   (len <= FRAME_MAX).then_some((op, len))
}

fn refused(answer: &Json) -> bool {
   answer["evt"].as_str() == Some("ERROR")
}

struct Link {
   application: u64,
   pipe:        Pipe,
}

static LINKS: Mutex<BTreeMap<String, Link>> = Mutex::new(BTreeMap::new());
static NONCE: AtomicU64 = AtomicU64::new(1);

fn connect(application: u64) -> Result<Link, PresenceRefusal> {
   let pipe = Pipe::ours().ok_or(PresenceRefusal::NoRichPresence)?;
   let hello = json!({ "v": 1, "client_id": application.to_string() });
   if !pipe.send(OP_HANDSHAKE, &hello) {
      return Err(PresenceRefusal::NoRichPresence);
   }
   let answer = pipe
      .answer(None, Instant::now() + ANSWER_WAIT)
      .ok_or(PresenceRefusal::Failed)?;
   if refused(&answer) || answer["evt"].as_str() != Some("READY") {
      log::warn!("rich presence: Discord turned down application {application}: {answer}");
      return Err(PresenceRefusal::BadApplication);
   }
   Ok(Link { application, pipe })
}

fn set_activity(link: &Link, activity: &Json) -> Result<(), PresenceRefusal> {
   link.pipe.drain();
   let nonce = format!("velacord-{}", NONCE.fetch_add(1, Ordering::Relaxed));
   let command = json!({
      "cmd": "SET_ACTIVITY",
      "args": { "pid": std::process::id(), "activity": activity },
      "nonce": nonce,
   });
   if !link.pipe.send(OP_FRAME, &command) {
      return Err(PresenceRefusal::NoRichPresence);
   }
   let answer = link
      .pipe
      .answer(Some(&nonce), Instant::now() + ANSWER_WAIT)
      .ok_or(PresenceRefusal::Failed)?;
   if refused(&answer) {
      log::warn!("rich presence: Discord refused the activity: {answer}");
      return Err(PresenceRefusal::Refused);
   }
   Ok(())
}

pub fn show(plugin: &str, application: u64, activity: &Json) -> Result<(), PresenceRefusal> {
   let mut links = LINKS.lock().unwrap_or_else(PoisonError::into_inner);
   if links
      .get(plugin)
      .is_some_and(|link| link.application != application)
   {
      links.remove(plugin);
   }
   if let Some(link) = links.get(plugin) {
      match set_activity(link, activity) {
         Err(PresenceRefusal::NoRichPresence | PresenceRefusal::Failed) => {
            links.remove(plugin);
         },
         done => return done,
      }
   }
   let link = connect(application)?;
   let done = set_activity(&link, activity);
   if done.is_ok() {
      links.insert(plugin.to_owned(), link);
   }
   done
}

pub fn clear(plugin: &str) {
   let link = LINKS
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .remove(plugin);
   if let Some(link) = link {
      link.pipe.send(OP_CLOSE, &json!({}));
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn frames_are_little_endian_op_and_length() {
      let bytes = frame(OP_FRAME, &json!({ "a": 1 }));
      assert_eq!(&bytes[..4], &1_u32.to_le_bytes());
      assert_eq!(&bytes[4..8], &7_u32.to_le_bytes());
      assert_eq!(&bytes[8..], br#"{"a":1}"#);
      let head = <[u8; 8]>::try_from(&bytes[..8]).unwrap();
      assert_eq!(unframe_head(head), Some((OP_FRAME, 7)));
   }

   #[test]
   fn oversized_frames_are_dropped() {
      let mut head = [0_u8; 8];
      head[4..].copy_from_slice(&u32::MAX.to_le_bytes());
      assert_eq!(unframe_head(head), None);
   }

   #[test]
   fn errors_count_as_refused() {
      assert!(refused(&json!({ "evt": "ERROR", "data": { "code": 4000 } })));
      assert!(!refused(&json!({ "evt": null, "cmd": "SET_ACTIVITY" })));
   }
}
