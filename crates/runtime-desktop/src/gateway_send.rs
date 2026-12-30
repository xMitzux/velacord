use std::{
   ffi::c_void,
   iter,
   panic::{
      self,
      AssertUnwindSafe,
   },
   ptr,
   slice,
   str,
   sync::OnceLock,
};

use phoenix_hook::image::{
   Image,
   answers_by_place,
   calls_by_place,
};
use phoenix_runtime::gateway::{
   SendVerdict,
   see_send,
};
use phoenix_sigs::locate::gateway::{
   self,
   TEXT_MESSAGE_TAG,
};

use crate::{
   detour::{
      X86_STUB,
      address_of,
      function_at,
   },
   discord::{
      HostAllocCall,
      HostDeallocCall,
      VecParts,
      allocator_of_discord,
   },
   located::{
      self,
      LazyMap,
      OrWarn as _,
   },
};

type SendCall = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut Outgoing) -> *mut c_void;

const LONGEST: usize = 16 << 20;

#[repr(C)]
struct Outgoing {
   kind: u64,
   text: VecParts,
}

struct Socket {
   send:  SendCall,
   sent:  u64,
   alloc: Option<HostAllocCall>,
   free:  Option<HostDeallocCall>,
}

static SOCKET: OnceLock<Socket> = OnceLock::new();

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
   let found = located::get("gateway::send", || gateway::send(ix));
   let without = "plugins do not see what Discord sends";
   let Some(found) = found.or_warn("gateway send", without) else {
      return;
   };
   let own = address_of(send as SendCall);
   let ends = if X86_STUB {
      Some((found.send, own))
   } else {
      calls_by_place(found.send).zip(answers_by_place(own))
   };
   let Some((theirs, own)) = ends else {
      return log::warn!("outgoing frames: the arm64 bridges got no memory");
   };
   let (alloc, free) = allocator_of_discord();
   SOCKET.get_or_init(|| {
      Socket {
         send: function_at(theirs),
         sent: found.sent,
         alloc,
         free,
      }
   });
   let writes: Vec<_> = found.slots.into_iter().zip(iter::repeat(own)).collect();
   if let Err(err) = unsafe { image.exchange_words(&writes) } {
      return log::error!("trouble with sending to Discord: {err}");
   }
   log::info!("gateway send: hooked {} places", writes.len());
}

unsafe extern "C" fn send(
   out: *mut c_void,
   socket: *mut c_void,
   message: *mut Outgoing,
) -> *mut c_void {
   let discord = SOCKET.wait();
   let goes_out = panic::catch_unwind(AssertUnwindSafe(|| {
      let message = unsafe { message.as_mut() };
      message.is_none_or(|message| unsafe { discord.ask(message, see_send) })
   }))
   .unwrap_or_else(|_| {
      log::error!("gateway send: a plugin check failed, the message goes out as it is");
      true
   });
   if goes_out {
      return unsafe { (discord.send)(out, socket, message) };
   }
   if let Some(out) = unsafe { out.cast::<u64>().as_mut() } {
      *out = discord.sent;
   }
   out
}

impl Outgoing {
   unsafe fn json(&self) -> Option<&str> {
      let VecParts { cap, ptr, len } = self.text;
      if self.kind != TEXT_MESSAGE_TAG || ptr.is_null() || !(1..=LONGEST.min(cap)).contains(&len) {
         return None;
      }
      let text = str::from_utf8(unsafe { slice::from_raw_parts(ptr, len) }).ok()?;
      text.trim_start().starts_with('{').then_some(text)
   }
}

impl Socket {
   unsafe fn ask(&self, message: &mut Outgoing, verdict: impl FnOnce(&str) -> SendVerdict) -> bool {
      let Some(json) = (unsafe { message.json() }) else {
         return true;
      };
      match verdict(json) {
         SendVerdict::Pass => true,
         SendVerdict::Replace(json) => {
            unsafe { self.replace(&mut message.text, json.as_bytes()) };
            true
         },
         SendVerdict::Drop => {
            unsafe { self.return_it(&message.text) };
            message.text = VecParts {
               cap: 0,
               ptr: ptr::null_mut(),
               len: 0,
            };
            false
         },
      }
   }

   unsafe fn return_it(&self, text: &VecParts) {
      if let Some(free) = self.free
         && text.cap > 0
         && !text.ptr.is_null()
      {
         unsafe { free(text.ptr, text.cap, 1) };
      }
   }

   unsafe fn replace(&self, text: &mut VecParts, json: &[u8]) {
      if json.len() > text.cap {
         let (Some(alloc), Some(_)) = (self.alloc, self.free) else {
            return log::warn!(
               "gateway send: a longer message needs Discord's memory, the old text goes out"
            );
         };
         let room = unsafe { alloc(json.len(), 1) };
         if room.is_null() {
            return;
         }
         unsafe { self.return_it(text) };
         text.ptr = room;
         text.cap = json.len();
      }
      unsafe { ptr::copy_nonoverlapping(json.as_ptr(), text.ptr, json.len()) };
      text.len = json.len();
   }
}

#[cfg(test)]
mod tests {
   use std::{
      alloc::{
         Layout,
         alloc,
         dealloc,
      },
      sync::atomic::{
         AtomicIsize,
         Ordering,
      },
   };

   use super::*;

   static HELD: AtomicIsize = AtomicIsize::new(0);

   unsafe extern "C" fn take(size: usize, align: usize) -> *mut u8 {
      HELD.fetch_add(size.cast_signed(), Ordering::Relaxed);
      unsafe { alloc(Layout::from_size_align(size, align).expect("layout")) }
   }

   unsafe extern "C" fn free(at: *mut u8, size: usize, align: usize) {
      HELD.fetch_sub(size.cast_signed(), Ordering::Relaxed);
      unsafe { dealloc(at, Layout::from_size_align(size, align).expect("layout")) }
   }

   unsafe extern "C" fn unused(out: *mut c_void, _: *mut c_void, _: *mut Outgoing) -> *mut c_void {
      out
   }

   const fn socket(own_memory: bool) -> Socket {
      Socket {
         send:  unused,
         sent:  3,
         alloc: if own_memory { Some(take) } else { None },
         free:  if own_memory { Some(free) } else { None },
      }
   }

   fn message(kind: u64, text: &str, spare: usize) -> Outgoing {
      let cap = text.len() + spare;
      let room = unsafe { take(cap, 1) };
      unsafe { ptr::copy_nonoverlapping(text.as_ptr(), room, text.len()) };
      Outgoing {
         kind,
         text: VecParts {
            cap,
            ptr: room,
            len: text.len(),
         },
      }
   }

   fn read(message: &Outgoing) -> &str {
      str::from_utf8(unsafe { slice::from_raw_parts(message.text.ptr, message.text.len) })
         .expect("text")
   }

   fn never(json: &str) -> SendVerdict {
      panic!("asked about {json}")
   }

   #[test]
   fn what_discord_sends_is_untouched_replaced_or_dropped() {
      let socket = socket(true);
      unsafe {
         let mut same = message(TEXT_MESSAGE_TAG, "{\"op\":1}", 4);
         let before = (same.text.cap, same.text.ptr, same.text.len);
         assert!(socket.ask(&mut same, |json| {
            assert_eq!(json, "{\"op\":1}");
            SendVerdict::Pass
         }));
         assert_eq!((same.text.cap, same.text.ptr, same.text.len), before);
         assert_eq!(read(&same), "{\"op\":1}");

         let kept = same.text.ptr;
         assert!(socket.ask(&mut same, |_| {
            SendVerdict::Replace("{\"op\":22}".to_owned())
         }));
         assert_eq!((read(&same), same.text.ptr), ("{\"op\":22}", kept));

         assert!(socket.ask(&mut same, |_| {
            SendVerdict::Replace("{\"op\":3,\"d\":\"longer\"}".to_owned())
         }));
         assert_eq!(read(&same), "{\"op\":3,\"d\":\"longer\"}");
         assert_eq!(same.text.cap, same.text.len);

         assert!(!socket.ask(&mut same, |_| SendVerdict::Drop));
         assert!(same.text.ptr.is_null());
         assert_eq!((same.text.cap, same.text.len), (0, 0));
      }
      assert_eq!(HELD.load(Ordering::Relaxed), 0);
   }

   #[test]
   fn everything_that_is_not_json_text_goes_out_unasked() {
      let socket = socket(false);
      let mut json = b"{\"op\":1}".to_vec();
      let whole = |kind, cap, len| {
         Outgoing {
            kind,
            text: VecParts {
               cap,
               ptr: ptr::null_mut(),
               len,
            },
         }
      };
      let mut cases = [
         whole(TEXT_MESSAGE_TAG + 1, 8, 8),
         whole(TEXT_MESSAGE_TAG, 8, 0),
         whole(TEXT_MESSAGE_TAG, 4, 8),
      ];
      for case in &mut cases {
         case.text.ptr = json.as_mut_ptr();
         assert!(unsafe { socket.ask(case, never) });
      }
      let mut empty = whole(TEXT_MESSAGE_TAG, 8, 8);
      assert!(unsafe { socket.ask(&mut empty, never) });
      for bytes in [&mut b"hello   ".to_vec(), &mut vec![b'{', 0xFF, 0xFE]] {
         let mut case = whole(TEXT_MESSAGE_TAG, bytes.len(), bytes.len());
         case.text.ptr = bytes.as_mut_ptr();
         assert!(unsafe { socket.ask(&mut case, never) });
      }
      assert_eq!(json, b"{\"op\":1}");
   }

   #[test]
   fn without_discords_memory_a_longer_text_is_not_swapped() {
      let mut json = b"{\"op\":1}".to_vec();
      let mut message = Outgoing {
         kind: TEXT_MESSAGE_TAG,
         text: VecParts {
            cap: json.len(),
            ptr: json.as_mut_ptr(),
            len: json.len(),
         },
      };
      let longer = |_: &str| SendVerdict::Replace("{\"op\":1,\"d\":0}".to_owned());
      assert!(unsafe { socket(false).ask(&mut message, longer) });
      assert_eq!(read(&message), "{\"op\":1}");
   }
}
