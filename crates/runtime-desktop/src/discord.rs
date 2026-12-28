use std::{
   ffi::c_void,
   sync::OnceLock,
};

use phoenix_hook::image::Image;
use phoenix_runtime::{
   discord::{
      DiscordError,
      InFlight,
      RequestAction,
      track_response,
      watch_logged,
      watch_response,
   },
   fetch::Response,
};
use phoenix_sigs::locate::http::{
   self,
   HostHeap,
   HttpTransport,
   RequestLayout,
};

mod authorize;
mod bytes;
mod headers;
mod local;
mod memory;
mod messages;
mod outgoing;
mod replies;
mod request;
mod session;

pub use self::{
   authorize::authorize,
   memory::RawVec,
};
use self::{
   headers::Headers,
   memory::Object,
   request::Request,
};
use crate::{
   detour::{
      Original,
      X86_CODE,
      function_at,
      guarded,
   },
   gpui,
   located::{
      self,
      LazyIndex,
   },
};

type SendFn = unsafe fn(*const c_void, *mut c_void) -> Object;
pub type HostAllocFn = unsafe extern "C" fn(usize, usize) -> *mut u8;
pub type HostDeallocFn = unsafe extern "C" fn(*mut u8, usize, usize);
type Allocator = (Option<HostAllocFn>, Option<HostDeallocFn>);

static SEND: Original<SendFn> = Original::new();
static LAYOUT: OnceLock<RequestLayout> = OnceLock::new();
static ALLOCATOR: OnceLock<Allocator> = OnceLock::new();

pub fn host_allocator() -> Allocator {
   #[cfg(test)]
   if let Some(allocator) = tests::allocator() {
      return allocator;
   }
   ALLOCATOR.get().copied().unwrap_or_default()
}

pub fn hooked() -> bool {
   SEND.is_hooked()
}

pub fn install(image: &Image<'static>, ix: &LazyIndex<'_>) {
   let found = match located::get("http::http_transport", || http::http_transport(ix)) {
      Ok(found) => found,
      Err(err) => return log::warn!("discord desktop: HTTP transport: {err}"),
   };
   LAYOUT.get_or_init(|| found.request);
   ALLOCATOR.get_or_init(|| find_allocator(ix, &found));
   replies::find(&found);
   let what = "discord desktop: HTTP send not hooked";
   if unsafe { SEND.at_entry(image, found.send.func, send_detour, what) } {
      outgoing::install(ix, &found);
      replies::watch(image, &found.poll.slots);
   }
}

fn find_allocator(ix: &LazyIndex<'_>, found: &HttpTransport) -> Allocator {
   let mut heap = found.heap;
   if !X86_CODE
      && heap.alloc.is_none()
      && let Some(near) = gpui::alloc_or_oom_addr()
   {
      match located::get("http::host_allocator", || http::host_allocator(ix, near)) {
         Ok((alloc, free)) => {
            heap = HostHeap {
               alloc: Some(alloc),
               free:  Some(free),
            };
         },
         Err(err) => log::warn!("discord desktop: {err}, response bodies can't grow"),
      }
   }
   (heap.alloc.map(function_at), heap.free.map(function_at))
}

unsafe fn send_detour(client: *const c_void, place: *mut c_void) -> Object {
   let watched = match LAYOUT.get() {
      Some(&layout) if !place.is_null() => unsafe { look_at(client, place, layout) },
      _ => None,
   };
   let future = unsafe { SEND.function()(client, place) };
   if let Some(watched) = watched
      && !future.data.is_null()
   {
      track_response(future.data.addr() as u64, watched);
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
   layout: RequestLayout,
) -> Option<InFlight> {
   let action = checked(|| unsafe {
      let request = Request::at(place, layout);
      let sent = request.read();
      outgoing::learn(client, place, &request, &sent);
      messages::decide(&sent)
   });
   let act = || {
      let mut request = unsafe { Request::at(place, layout) };
      match action.unwrap_or(RequestAction::Pass) {
         RequestAction::Pass => {},
         RequestAction::Replace(body) => request.set_body(body),
         RequestAction::Drop => {
            messages::stop(&mut request);
            return None;
         },
         RequestAction::Respond { status, body } => {
            messages::respond(&mut request, status, body);
            return None;
         },
      }
      replies::known()?;
      let sent = unsafe { request.read() };
      let watched = watch_response(&sent.method, &sent.url);
      watch_logged(&sent.method, &sent.url, &sent.headers, sent.body, watched)
   };
   checked(act).flatten()
}

pub fn send(
   method: &str,
   path: &str,
   headers: Headers,
   body: Vec<u8>,
) -> Result<Response, DiscordError> {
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
