use std::{
   collections::VecDeque,
   ffi::c_void,
   panic::AssertUnwindSafe,
   ptr::{
      NonNull,
      null_mut,
   },
   sync::{
      Mutex,
      Once,
      PoisonError,
      atomic::{
         AtomicBool,
         AtomicPtr,
         Ordering,
      },
   },
};

use phoenix_hook::Inline;

const DISCOVERY_LEN: usize = 74;
const DISCOVERY_HEAD: [u8; 4] = [0x00, 0x01, 0x00, 0x46];
const REMEMBERED: usize = 64;
const PAUSE_MS: u32 = 50;

pub struct Sockets {
   seen: Mutex<VecDeque<usize>>,
}

impl Sockets {
   pub const fn new() -> Self {
      Self {
         seen: Mutex::new(VecDeque::new()),
      }
   }

   pub fn first_discovery(&self, enabled: bool, socket: usize, len: usize, head: &[u8]) -> bool {
      if !enabled || len != DISCOVERY_LEN || !head.starts_with(&DISCOVERY_HEAD) {
         return false;
      }
      let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
      if seen.contains(&socket) {
         return false;
      }
      if seen.len() >= REMEMBERED {
         seen.pop_front();
      }
      seen.push_back(socket);
      true
   }

   pub fn forget(&self, socket: usize) {
      self
         .seen
         .lock()
         .unwrap_or_else(PoisonError::into_inner)
         .retain(|&known| known != socket);
   }
}

#[repr(C)]
struct WsaBuf {
   len: u32,
   buf: *const u8,
}

#[repr(C)]
struct WsaMsg {
   name:      *const c_void,
   name_span: i32,
   buffers:   *const WsaBuf,
   count:     u32,
   control:   WsaBuf,
   flags:     u32,
}

type SendTo = unsafe extern "system" fn(usize, *const u8, i32, i32, *const c_void, i32) -> i32;
type WsaSendTo = unsafe extern "system" fn(
   usize,
   *const WsaBuf,
   u32,
   *mut u32,
   u32,
   *const c_void,
   i32,
   *mut c_void,
   *mut c_void,
) -> i32;
type WsaSendMsg =
   unsafe extern "system" fn(usize, *const WsaMsg, u32, *mut u32, *mut c_void, *mut c_void) -> i32;
type CloseSocket = unsafe extern "system" fn(usize) -> i32;

static ENABLED: AtomicBool = AtomicBool::new(false);
static SOCKETS: Sockets = Sockets::new();
static INSTALL: Once = Once::new();
static READY: AtomicBool = AtomicBool::new(false);

static SEND_TO: AtomicPtr<c_void> = AtomicPtr::new(null_mut());
static WSA_SEND_TO: AtomicPtr<c_void> = AtomicPtr::new(null_mut());
static WSA_SEND_MSG: AtomicPtr<c_void> = AtomicPtr::new(null_mut());
static CLOSE_SOCKET: AtomicPtr<c_void> = AtomicPtr::new(null_mut());
static PLAIN_SEND_TO: AtomicPtr<c_void> = AtomicPtr::new(null_mut());

#[link(name = "kernel32")]
unsafe extern "system" {
   fn GetModuleHandleW(name: *const u16) -> *mut c_void;
   fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
   fn Sleep(ms: u32);
}

pub fn ready() -> bool {
   INSTALL.call_once(install);
   READY.load(Ordering::Acquire)
}

pub fn enable(on: bool) {
   let was = ENABLED.swap(on, Ordering::AcqRel);
   if was != on {
      log::info!("voice blocks: {}", if on { "on" } else { "off" });
   }
}

fn install() {
   let name: Vec<u16> = "ws2_32.dll".encode_utf16().chain([0]).collect();
   let module = unsafe { GetModuleHandleW(name.as_ptr()) };
   if module.is_null() {
      log::warn!("voice blocks: ws2_32 is not loaded, nothing is changed");
      return;
   }
   let lookup = |symbol: &std::ffi::CStr| {
      NonNull::new(unsafe { GetProcAddress(module, symbol.as_ptr().cast()) })
   };
   if let Some(plain) = lookup(c"sendto") {
      PLAIN_SEND_TO.store(plain.as_ptr(), Ordering::Release);
   }
   let hooks: [(&std::ffi::CStr, *const (), &'static AtomicPtr<c_void>); 4] = [
      (c"sendto", send_to_detour as *const (), &SEND_TO),
      (c"WSASendTo", wsa_send_to_detour as *const (), &WSA_SEND_TO),
      (
         c"WSASendMsg",
         wsa_send_msg_detour as *const (),
         &WSA_SEND_MSG,
      ),
      (
         c"closesocket",
         close_socket_detour as *const (),
         &CLOSE_SOCKET,
      ),
   ];
   let mut hooked = 0;
   for (symbol, detour, slot) in hooks {
      let name = symbol.to_string_lossy();
      let (Some(target), Some(detour)) = (lookup(symbol), NonNull::new(detour.cast_mut().cast()))
      else {
         log::warn!("voice blocks: no {name} in ws2_32");
         continue;
      };
      match unsafe { Inline::attach_within(target, detour, slot) } {
         Ok(_) => hooked += 1,
         Err(err) => log::warn!("voice blocks: can't follow {name}: {err}"),
      }
   }
   let sending = !SEND_TO.load(Ordering::Acquire).is_null()
      || !WSA_SEND_TO.load(Ordering::Acquire).is_null()
      || !WSA_SEND_MSG.load(Ordering::Acquire).is_null();
   READY.store(sending, Ordering::Release);
   log::info!("voice blocks: hooked {hooked} of 4 socket calls");
}

fn nudge(socket: usize, to: *const c_void, to_len: i32) {
   let send = {
      let hooked = SEND_TO.load(Ordering::Acquire);
      if hooked.is_null() {
         PLAIN_SEND_TO.load(Ordering::Acquire)
      } else {
         hooked
      }
   };
   if send.is_null() {
      return;
   }
   let send = unsafe { std::mem::transmute::<*mut c_void, SendTo>(send) };
   for byte in [0x00u8, 0x01] {
      unsafe { send(socket, &raw const byte, 1, 0, to, to_len) };
   }
   unsafe { Sleep(PAUSE_MS) };
   log::info!("voice blocks: sent the extra packets before the call started");
}

fn check(socket: usize, len: usize, head: impl FnOnce() -> [u8; 4]) -> bool {
   std::panic::catch_unwind(AssertUnwindSafe(|| {
      let enabled = ENABLED.load(Ordering::Acquire);
      enabled && len == DISCOVERY_LEN && SOCKETS.first_discovery(enabled, socket, len, &head())
   }))
   .unwrap_or(false)
}

unsafe fn gather(buffers: *const WsaBuf, count: u32) -> (usize, [u8; 4]) {
   let mut total = 0usize;
   let mut head = [0xFFu8; 4];
   let mut filled = 0;
   if buffers.is_null() {
      return (0, head);
   }
   for index in 0..count as usize {
      let buffer = unsafe { &*buffers.add(index) };
      let len = buffer.len as usize;
      if !buffer.buf.is_null() {
         let take = len.min(head.len() - filled);
         for offset in 0..take {
            head[filled + offset] = unsafe { *buffer.buf.add(offset) };
         }
         filled += take;
      }
      total = total.saturating_add(len);
   }
   (total, head)
}

unsafe extern "system" fn send_to_detour(
   socket: usize,
   buf: *const u8,
   len: i32,
   flags: i32,
   to: *const c_void,
   to_len: i32,
) -> i32 {
   let size = usize::try_from(len).unwrap_or(0);
   if !buf.is_null()
      && check(socket, size, || {
         let mut head = [0u8; 4];
         for (offset, slot) in head.iter_mut().enumerate() {
            *slot = unsafe { *buf.add(offset) };
         }
         head
      })
   {
      nudge(socket, to, to_len);
   }
   let original =
      unsafe { std::mem::transmute::<*mut c_void, SendTo>(SEND_TO.load(Ordering::Acquire)) };
   unsafe { original(socket, buf, len, flags, to, to_len) }
}

unsafe extern "system" fn wsa_send_to_detour(
   socket: usize,
   buffers: *const WsaBuf,
   count: u32,
   sent: *mut u32,
   flags: u32,
   to: *const c_void,
   to_len: i32,
   overlapped: *mut c_void,
   routine: *mut c_void,
) -> i32 {
   if ENABLED.load(Ordering::Acquire) {
      let (size, head) = unsafe { gather(buffers, count) };
      if check(socket, size, || head) {
         nudge(socket, to, to_len);
      }
   }
   let original =
      unsafe { std::mem::transmute::<*mut c_void, WsaSendTo>(WSA_SEND_TO.load(Ordering::Acquire)) };
   unsafe {
      original(
         socket, buffers, count, sent, flags, to, to_len, overlapped, routine,
      )
   }
}

unsafe extern "system" fn wsa_send_msg_detour(
   socket: usize,
   msg: *const WsaMsg,
   flags: u32,
   sent: *mut u32,
   overlapped: *mut c_void,
   routine: *mut c_void,
) -> i32 {
   if ENABLED.load(Ordering::Acquire) && !msg.is_null() {
      let msg_ref = unsafe { &*msg };
      let (size, head) = unsafe { gather(msg_ref.buffers, msg_ref.count) };
      if check(socket, size, || head) {
         nudge(socket, msg_ref.name, msg_ref.name_span);
      }
   }
   let original = unsafe {
      std::mem::transmute::<*mut c_void, WsaSendMsg>(WSA_SEND_MSG.load(Ordering::Acquire))
   };
   unsafe { original(socket, msg, flags, sent, overlapped, routine) }
}

unsafe extern "system" fn close_socket_detour(socket: usize) -> i32 {
   let _ = std::panic::catch_unwind(|| SOCKETS.forget(socket));
   let original = unsafe {
      std::mem::transmute::<*mut c_void, CloseSocket>(CLOSE_SOCKET.load(Ordering::Acquire))
   };
   unsafe { original(socket) }
}

#[cfg(test)]
mod tests {
   use super::{
      DISCOVERY_HEAD,
      REMEMBERED,
      Sockets,
      WsaBuf,
      gather,
   };

   fn discovery() -> Vec<u8> {
      let mut packet = vec![0u8; 74];
      packet[..4].copy_from_slice(&DISCOVERY_HEAD);
      packet
   }

   #[test]
   fn first_discovery_per_socket_only() {
      let sockets = Sockets::new();
      let packet = discovery();
      assert!(sockets.first_discovery(true, 7, packet.len(), &packet[..4]));
      assert!(!sockets.first_discovery(true, 7, packet.len(), &packet[..4]));
      assert!(sockets.first_discovery(true, 8, packet.len(), &packet[..4]));
   }

   #[test]
   fn ignores_other_packets() {
      let sockets = Sockets::new();
      let packet = discovery();
      assert!(!sockets.first_discovery(true, 1, 73, &packet[..4]));
      assert!(!sockets.first_discovery(true, 1, 75, &packet[..4]));
      assert!(!sockets.first_discovery(true, 1, 74, &[0x00, 0x02, 0x00, 0x46]));
      assert!(!sockets.first_discovery(true, 1, 74, &[0x80, 0x78, 0x00, 0x01]));
      assert!(!sockets.first_discovery(true, 1, 74, &[0x00, 0x01]));
      assert!(sockets.first_discovery(true, 1, 74, &packet[..4]));
   }

   #[test]
   fn nothing_when_switched_off() {
      let sockets = Sockets::new();
      let packet = discovery();
      assert!(!sockets.first_discovery(false, 3, 74, &packet[..4]));
      assert!(sockets.first_discovery(true, 3, 74, &packet[..4]));
   }

   #[test]
   fn closed_sockets_start_over() {
      let sockets = Sockets::new();
      let packet = discovery();
      assert!(sockets.first_discovery(true, 5, 74, &packet[..4]));
      sockets.forget(5);
      assert!(sockets.first_discovery(true, 5, 74, &packet[..4]));
   }

   #[test]
   fn stays_bounded() {
      let sockets = Sockets::new();
      let packet = discovery();
      for socket in 0..REMEMBERED * 3 {
         assert!(sockets.first_discovery(true, socket, 74, &packet[..4]));
      }
      assert_eq!(sockets.seen.lock().unwrap().len(), REMEMBERED);
      assert!(sockets.first_discovery(true, 0, 74, &packet[..4]));
      assert!(!sockets.first_discovery(true, REMEMBERED * 3 - 1, 74, &packet[..4]));
   }

   #[test]
   fn gathers_split_buffers() {
      let packet = discovery();
      let parts = [
         WsaBuf {
            len: 1,
            buf: packet.as_ptr(),
         },
         WsaBuf {
            len: 0,
            buf: std::ptr::null(),
         },
         WsaBuf {
            len: 73,
            buf: packet[1..].as_ptr(),
         },
      ];
      let (size, head) = unsafe { gather(parts.as_ptr(), 3) };
      assert_eq!(size, 74);
      assert_eq!(head, DISCOVERY_HEAD);
      assert_eq!(unsafe { gather(std::ptr::null(), 2) }.0, 0);
   }
}
