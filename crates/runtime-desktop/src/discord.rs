use std::{
   ffi::c_void,
   sync::OnceLock,
};

use phoenix_hook::image::Image;
use phoenix_runtime::{
   discord::{
      ApiFault,
      PendingCall,
      RequestVerdict,
      expect_response,
      follow_response,
      watch_call,
   },
   fetch::Response,
};
use phoenix_sigs::locate::http::{
   self,
   HostHeap,
   ShapeOfRequest,
   TransportForHttp,
};

mod authorize;
mod bytes;
mod headers;
mod local;
pub mod memory;
mod messages;
mod outgoing;
mod replies;
mod request;
mod session;

pub use self::{
   authorize::authorize,
   memory::VecParts,
};
use self::{
   headers::Headers,
   memory::Object,
   request::Request,
};
use crate::{
   detour::{
      Original,
      X86_STUB,
      function_at,
      guarded,
   },
   gpui,
   located::{
      self,
      LazyMap,
      OrWarn as _,
   },
};

type SendCall = unsafe fn(*const c_void, *mut c_void) -> Object;
pub type HostAllocCall = unsafe extern "C" fn(usize, usize) -> *mut u8;
pub type HostDeallocCall = unsafe extern "C" fn(*mut u8, usize, usize);
type Allocator = (Option<HostAllocCall>, Option<HostDeallocCall>);

static SEND: Original<SendCall> = Original::new();
static LAYOUT: OnceLock<ShapeOfRequest> = OnceLock::new();
static ALLOCATOR: OnceLock<Allocator> = OnceLock::new();

pub fn allocator_of_discord() -> Allocator {
   #[cfg(test)]
   if let Some(allocator) = tests::allocator() {
      return allocator;
   }
   ALLOCATOR.get().copied().unwrap_or_default()
}

pub fn hooked() -> bool {
   SEND.is_hooked()
}

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
   let Some(found) = located::get("http::transport_for_http", || http::transport_for_http(ix))
      .or_warn("Discord's HTTP code", "")
   else {
      return;
   };
   LAYOUT.get_or_init(|| found.request);
   ALLOCATOR.get_or_init(|| find_allocator(ix, &found));
   replies::find(&found);
   let what = "Discord's sending isn't followed";
   if unsafe { SEND.at_entry(image, found.send.func, send_instead, what) } {
      outgoing::install(ix, &found);
      replies::watch(image, &found.poll.slots);
   }
}

fn find_allocator(ix: &LazyMap<'_>, found: &TransportForHttp) -> Allocator {
   let mut heap = found.heap;
   if !X86_STUB
      && heap.alloc.is_none()
      && let Some(near) = gpui::allocator_address()
   {
      match located::get("http::allocator_of_discord", || {
         http::allocator_of_discord(ix, near)
      }) {
         Ok((alloc, free)) => {
            heap = HostHeap {
               alloc: Some(alloc),
               free:  Some(free),
            };
         },
         Err(err) => log::warn!("answers: {err}, so a body keeps its length"),
      }
   }
   (heap.alloc.map(function_at), heap.free.map(function_at))
}

unsafe fn send_instead(client: *const c_void, place: *mut c_void) -> Object {
   let watched = match LAYOUT.get() {
      Some(&layout) if !place.is_null() => unsafe { look_at(client, place, layout) },
      _ => None,
   };
   let future = unsafe { SEND.function()(client, place) };
   if let Some(watched) = watched
      && !future.data.is_null()
   {
      follow_response(future.data.addr() as u64, watched);
   }
   future
}

fn checked<T>(work: impl FnOnce() -> T) -> Option<T> {
   let done = guarded(work);
   if done.is_none() {
      log::error!("discord desktop: reading a request panicked");
   }
   done
}

unsafe fn look_at(
   client: *const c_void,
   place: *mut c_void,
   layout: ShapeOfRequest,
) -> Option<PendingCall> {
   let action = checked(|| unsafe {
      let request = Request::at(place, layout);
      let sent = request.read();
      outgoing::learn(client, place, &request, &sent);
      messages::decide(&sent)
   });
   let act = || {
      let mut request = unsafe { Request::at(place, layout) };
      match action.unwrap_or(RequestVerdict::Pass) {
         RequestVerdict::Pass => {},
         RequestVerdict::Replace(body) => request.set_body(body),
         RequestVerdict::Drop => {
            messages::stop(&mut request);
            return None;
         },
         RequestVerdict::Respond { status, body } => {
            messages::respond(&mut request, status, body);
            return None;
         },
      }
      replies::known()?;
      let sent = unsafe { request.read() };
      let watched = expect_response(&sent.method, &sent.url);
      watch_call(&sent.method, &sent.url, &sent.headers, sent.body, watched)
   };
   checked(act).flatten()
}

pub fn send(
   method: &str,
   path: &str,
   headers: Headers,
   body: Vec<u8>,
) -> Result<Response, ApiFault> {
   let (url, headers) = session::prepare(path, headers)?;
   outgoing::send(method, &url, headers, body)
}

#[cfg(test)]
pub mod tests {
   use std::{
      cell::Cell,
      ptr,
   };

   use super::*;
   use crate::host::tests::{
      give,
      take,
   };

   thread_local! {
      static BLOCKS: Cell<Option<usize>> = const { Cell::new(None) };
   }

   unsafe extern "C" fn take_one(bytes: usize, align: usize) -> *mut u8 {
      match BLOCKS.get() {
         None | Some(0) => ptr::null_mut(),
         Some(left) => {
            BLOCKS.set(Some(left - 1));
            unsafe { take(bytes, align) }
         },
      }
   }

   pub fn allocator() -> Option<Allocator> {
      BLOCKS.get().map(|_| (Some(take_one as _), Some(give as _)))
   }

   pub fn with_blocks<T>(most: usize, work: impl FnOnce() -> T) -> T {
      BLOCKS.set(Some(most));
      let done = work();
      BLOCKS.set(None);
      done
   }
}
