use std::{
   ffi::c_void,
   mem,
   ptr,
   sync::OnceLock,
   task::Context,
};

use phoenix_hook::image::Image;
use phoenix_runtime::discord::{
   Checked,
   PendingCall,
   check_response,
   claim_response,
   note_response_headers,
   tell_response_watchers,
};
use phoenix_sigs::locate::http::{
   PIECES_BODY,
   PIECES_HEADERS,
   PIECES_RESULT_SIZE,
   ShapeOfResponse,
   TransportForHttp,
   WHOLE_RESULT_SIZE,
};

use super::{
   bytes::Bytes,
   headers::HeaderTable,
   memory::{
      Boxed,
      Object,
      VecParts,
   },
};
use crate::detour::{
   address_of,
   function_at,
   guarded,
};

#[repr(C)]
pub struct Whole {
   headers: HeaderTable,
   body:    VecParts,
   status:  u16,
   _rest:   [u8; 6],
}

#[repr(C)]
pub struct Streamed {
   pub tag:   u64,
   _response: [u64; 46],
   kind:      u64,
   body:      Object,
   _rest:     [u64; 7],
}

const _: () = assert!(
   size_of::<Whole>() == WHOLE_RESULT_SIZE
      && size_of::<Streamed>() == PIECES_RESULT_SIZE
      && mem::offset_of!(Streamed, kind) == PIECES_BODY
);

impl Whole {
   const WAITING: u64 = u64::MAX - 1;
   const FAILED: u64 = u64::MAX;

   const fn tag(&self) -> u64 {
      unsafe { ptr::from_ref(self).cast::<u64>().read() }
   }
}

impl Streamed {
   pub const WAITING: u64 = u64::MAX;
   pub const FAILED: u64 = 2;
   const STREAM: u64 = 1;

   pub fn stream(&self) -> Option<Object> {
      let Object { data, table } = self.body;
      let is_stream = self.kind == Self::STREAM && !data.is_null() && !table.is_null();
      is_stream.then_some(self.body)
   }

   pub const unsafe fn headers(&self) -> &HeaderTable {
      unsafe { &*ptr::from_ref(self).byte_add(PIECES_HEADERS).cast() }
   }

   pub const unsafe fn status(&self, at: usize) -> u16 {
      unsafe {
         ptr::from_ref(self)
            .byte_add(at)
            .cast::<u16>()
            .read_unaligned()
      }
   }
}

type WholeCall = unsafe fn(*mut c_void, *mut c_void) -> Whole;
pub type StreamedCall = unsafe fn(*mut c_void, *mut c_void) -> Streamed;

#[derive(Clone, Copy)]
pub enum Replies {
   Whole(WholeCall),
   Streamed { poll: StreamedCall, status: usize },
}

static REPLIES: OnceLock<Replies> = OnceLock::new();

pub fn known() -> Option<Replies> {
   REPLIES.get().copied()
}

pub fn find(found: &TransportForHttp) {
   let replies = match &found.response {
      Ok(ShapeOfResponse::Buffered) => Replies::Whole(function_at(found.poll.func)),
      Ok(ShapeOfResponse::Streamed { status }) => {
         Replies::Streamed {
            poll:   function_at(found.poll.func),
            status: *status,
         }
      },
      Err(err) => return log::warn!("answers: left as they are: {err}"),
   };
   REPLIES.get_or_init(|| replies);
}

pub fn watch(image: &Image<'static>, slots: &[usize]) {
   let detour = match known() {
      Some(Replies::Whole(_)) => address_of::<WholeCall>(whole),
      Some(Replies::Streamed { .. }) => address_of::<StreamedCall>(streamed),
      None => return,
   };
   let slots = Vec::from_iter(slots.iter().map(|&slot| (slot, detour)));
   match unsafe { image.exchange_words(&slots) } {
      Ok(_) => {
         log::info!(
            "answers: following what is sent and {} places that poll",
            slots.len()
         );
      },
      Err(err) => log::error!("answers: can't follow Discord's HTTP code: {err}"),
   }
}

fn checked<T>(work: impl FnOnce() -> T) -> Option<T> {
   let done = guarded(work);
   if done.is_none() {
      log::error!("discord desktop: reading a response panicked");
   }
   done
}

unsafe fn whole(future: *mut c_void, cx: *mut c_void) -> Whole {
   let Some(&Replies::Whole(poll)) = REPLIES.get() else {
      unreachable!("only a transport with whole replies is hooked like this");
   };
   let mut reply = unsafe { poll(future, cx) };
   if reply.tag() == Whole::WAITING {
      return reply;
   }
   let asked = claim_response(future.addr() as u64);
   if let Some(asked) = asked.filter(|_| reply.tag() != Whole::FAILED) {
      checked(|| unsafe { ask_plugins(&mut reply, asked) });
   }
   reply
}

unsafe fn ask_plugins(reply: &mut Whole, asked: PendingCall) {
   note_response_headers(&asked, &unsafe { reply.headers.read() });
   let body = unsafe { reply.body.read() };
   let (status, changed) = tell_response_watchers(asked, reply.status.into(), body.to_vec());
   reply.status = u16::try_from(status).unwrap_or(reply.status);
   if changed != body && !unsafe { reply.body.set(&changed) } {
      log::warn!("answers: a longer body needs Discord's memory functions");
   }
}

unsafe fn streamed(future: *mut c_void, cx: *mut c_void) -> Streamed {
   let Some(&Replies::Streamed { poll, status }) = REPLIES.get() else {
      unreachable!("only a transport with streamed replies is hooked like this");
   };
   let mut reply = unsafe { poll(future, cx) };
   if reply.tag == Streamed::WAITING {
      return reply;
   }
   let asked = claim_response(future.addr() as u64);
   if let Some(asked) = asked.filter(|_| reply.tag != Streamed::FAILED) {
      let status = unsafe { reply.status(status) }.into();
      if let Some(stream) = reply.stream() {
         reply.body = Gathering::over(stream, asked, status);
      } else {
         checked(|| tell_response_watchers(asked, status, Vec::new()));
      }
   }
   reply
}

#[repr(C)]
pub struct Item {
   tag:   u64,
   bytes: Bytes,
}

impl Item {
   const CHUNK: u64 = 0;
   const END: u64 = 2;
   const WAITING: u64 = u64::MAX;

   const fn empty(tag: u64) -> Self {
      Self {
         tag,
         bytes: Bytes::number(0),
      }
   }

   fn of(body: Vec<u8>) -> Self {
      if body.is_empty() {
         return Self::empty(Self::END);
      }
      Self {
         tag:   Self::CHUNK,
         bytes: Bytes::new(body),
      }
   }
}

#[repr(C)]
struct StreamTable {
   drop:  unsafe fn(*mut c_void),
   size:  usize,
   align: usize,
   next:  unsafe fn(*mut c_void, *mut c_void) -> Item,
   hint:  unsafe fn(*const c_void) -> (usize, Option<usize>),
}

static GATHERING: StreamTable = StreamTable {
   drop: forget,
   size: 0,
   align: 1,
   next,
   hint,
};

unsafe fn forget(stream: *mut c_void) {
   drop(unsafe { Box::from_raw(stream.cast::<Gathering>()) });
}

const unsafe fn hint(_: *const c_void) -> (usize, Option<usize>) {
   (0, None)
}

unsafe fn next(stream: *mut c_void, cx: *mut c_void) -> Item {
   unsafe { (*stream.cast::<Gathering>()).next(cx) }
}

unsafe fn next_of(stream: Object, cx: *mut c_void) -> Item {
   unsafe {
      let table = &*stream.table.cast::<StreamTable>();
      (table.next)(stream.data, cx)
   }
}

struct Unread {
   asked: PendingCall,
   body:  Vec<u8>,
}

enum Stage {
   Reading,
   Asking(Checked),
   Over,
}

struct Gathering {
   stream: Boxed,
   status: i32,
   unread: Option<Unread>,
   stage:  Stage,
}

impl Gathering {
   fn over(stream: Object, asked: PendingCall, status: i32) -> Object {
      let gathering = Box::new(Self {
         stream: Boxed(stream),
         status,
         unread: Some(Unread {
            asked,
            body: Vec::new(),
         }),
         stage: Stage::Reading,
      });
      Object {
         data:  Box::into_raw(gathering).cast(),
         table: (&raw const GATHERING).cast(),
      }
   }

   unsafe fn next(&mut self, cx: *mut c_void) -> Item {
      while matches!(self.stage, Stage::Reading) {
         let item = unsafe { next_of(self.stream.0, cx) };
         match item.tag {
            Item::CHUNK => {
               if let Some(unread) = &mut self.unread {
                  unread.body.extend_from_slice(unsafe { item.bytes.read() });
               }
               unsafe { item.bytes.release() };
            },
            Item::WAITING => return item,
            Item::END => {
               self.stage = Stage::Over;
               let Some(Unread { asked, body }) = self.unread.take() else {
                  return item;
               };
               if !asked.waits_for_plugins() {
                  let status = self.status;
                  checked(|| tell_response_watchers(asked, status, body.clone()));
                  return Item::of(body);
               }
               self.stage = Stage::Asking(check_response(asked, self.status, body));
            },
            _ => {
               self.stage = Stage::Over;
               return item;
            },
         }
      }
      let Stage::Asking(answer) = &self.stage else {
         return Item::empty(Item::END);
      };
      let waker = unsafe { &*cx.cast::<Context<'_>>() }.waker();
      let Some((_, body)) = answer.poll(waker) else {
         return Item::empty(Item::WAITING);
      };
      self.stage = Stage::Over;
      Item::of(body)
   }
}

impl Drop for Gathering {
   fn drop(&mut self) {
      if let Some(Unread { asked, body }) = self.unread.take() {
         checked(|| tell_response_watchers(asked, self.status, body));
      }
   }
}

pub enum Next {
   Waiting,
   Chunk,
   End,
   Failed([usize; 4]),
}

pub unsafe fn read_next(stream: Object, cx: *mut c_void, body: &mut Vec<u8>) -> Next {
   let item = unsafe { next_of(stream, cx) };
   match item.tag {
      Item::CHUNK => {
         unsafe {
            body.extend_from_slice(item.bytes.read());
            item.bytes.release();
         }
         Next::Chunk
      },
      Item::END => Next::End,
      Item::WAITING => Next::Waiting,
      _ => Next::Failed(unsafe { ptr::from_ref(&item.bytes).cast::<[usize; 4]>().read() }),
   }
}

#[cfg(test)]
pub mod tests {
   use std::{
      cell::Cell,
      sync::Arc,
      task::Waker,
      thread,
      time::Duration,
   };

   use phoenix_runtime::{
      discord::{
         CallFilter,
         expect_response,
         unwatch_responses,
         watch_responses,
      },
      permissions::{
         Permission,
         Permissions,
      },
   };

   use super::{
      super::memory::Blocks,
      *,
   };

   pub const STATUS: usize = PIECES_BODY + 0x18;

   impl Streamed {
      pub fn with(status: u16, items: Vec<Item>) -> (Self, &'static Cell<usize>) {
         let (body, ended) = source(items);
         let mut reply = Self {
            tag: 0,
            _response: [0; 46],
            kind: Self::STREAM,
            body,
            _rest: [0; 7],
         };
         let headers = HeaderTable::build(&[], &mut Blocks::default()).unwrap();
         let place = ptr::from_mut(&mut reply).cast::<c_void>();
         unsafe {
            place
               .byte_add(PIECES_HEADERS)
               .cast::<HeaderTable>()
               .write(headers);
            place.byte_add(STATUS).cast::<u16>().write(status);
         }
         (reply, ended)
      }

      pub fn failed(error: [usize; 4]) -> Self {
         let (mut reply, _) = Self::with(0, Vec::new());
         reply.tag = Self::FAILED;
         reply._response[..4].copy_from_slice(&error.map(|word| word as u64));
         reply
      }

      pub fn without_stream() -> Self {
         let (mut reply, _) = Self::with(200, Vec::new());
         reply.kind = 0;
         reply
      }
   }

   pub struct Source {
      items: Vec<Item>,
      ended: &'static Cell<usize>,
   }

   pub fn source(items: Vec<Item>) -> (Object, &'static Cell<usize>) {
      let ended = &*Box::leak(Box::new(Cell::new(0)));
      let source = Object {
         data:  Box::into_raw(Box::new(Source { items, ended })).cast(),
         table: (&raw const SOURCE).cast(),
      };
      (source, ended)
   }

   unsafe fn end(source: *mut c_void) {
      let source = unsafe { Box::from_raw(source.cast::<Source>()) };
      source.ended.set(source.ended.get() + 1);
   }

   unsafe fn take(source: *mut c_void, _: *mut c_void) -> Item {
      unsafe { (*source.cast::<Source>()).items.remove(0) }
   }

   static SOURCE: StreamTable = StreamTable {
      drop: end,
      size: 0,
      align: 1,
      next: take,
      hint,
   };

   pub fn chunk(text: &str) -> Item {
      Item::of(text.as_bytes().to_vec())
   }

   pub const fn over() -> Item {
      Item::empty(Item::END)
   }

   pub const fn waiting() -> Item {
      Item::empty(Item::WAITING)
   }

   fn gathering(name: &str, items: Vec<Item>) -> (Object, &'static Cell<usize>) {
      let (source, ended) = source(items);
      let path = format!("/{name}");
      let filter = CallFilter {
         path_prefix: Some(path.clone()),
         ..CallFilter::default()
      };
      let permissions = Permissions([Permission::DiscordRead].into());
      let hook = u64::MAX;
      watch_responses(hook, filter, Arc::new(permissions), Permission::DiscordRead);
      let asked = expect_response("GET", &format!("https://discord.com/api/v9{path}")).unwrap();
      unwatch_responses(hook);
      (Gathering::over(source, asked, 200), ended)
   }

   fn take_next(stream: Object) -> (u64, String) {
      let mut cx = Context::from_waker(Waker::noop());
      let item = unsafe { next_of(stream, (&raw mut cx).cast()) };
      let body = String::from_utf8_lossy(unsafe { item.bytes.read() }).into_owned();
      unsafe { item.bytes.release() };
      (item.tag, body)
   }

   fn answered(stream: Object) -> (u64, String) {
      for _ in 0..500 {
         let next = take_next(stream);
         if next.0 != Item::WAITING {
            return next;
         }
         thread::sleep(Duration::from_millis(10));
      }
      panic!("no answer");
   }

   #[test]
   fn chunks_come_out_as_one_body_after_the_plugins() {
      let items = vec![chunk("one "), waiting(), chunk("two"), over()];
      let (stream, ended) = gathering("whole", items);
      assert_eq!(take_next(stream), (Item::WAITING, String::new()));
      assert_eq!(answered(stream), (Item::CHUNK, "one two".to_owned()));
      assert_eq!(take_next(stream), (Item::END, String::new()));
      assert_eq!(ended.get(), 0);
      drop(Boxed(stream));
      assert_eq!(ended.get(), 1);
   }

   #[test]
   fn an_empty_body_ends_at_once() {
      let (stream, _) = gathering("empty", vec![over()]);
      assert_eq!(answered(stream), (Item::END, String::new()));
      assert_eq!(Item::of(Vec::new()).tag, Item::END);
      drop(Boxed(stream));
   }

   #[test]
   fn a_broken_stream_hands_its_error_on() {
      let mut broken = chunk("why");
      broken.tag = 1;
      let (stream, _) = gathering("broken", vec![chunk("half"), broken]);
      assert_eq!(take_next(stream), (1, "why".to_owned()));
      assert_eq!(take_next(stream), (Item::END, String::new()));
      drop(Boxed(stream));
   }

   #[test]
   fn a_plugins_request_reads_item_by_item() {
      let mut broken = chunk("why");
      broken.tag = 1;
      let (source, _) = source(vec![chunk("a"), waiting(), broken, over()]);
      let mut body = Vec::new();
      let mut next = || unsafe { read_next(source, ptr::null_mut(), &mut body) };
      assert!(matches!(next(), Next::Chunk));
      assert!(matches!(next(), Next::Waiting));
      let Next::Failed([_, start, len, _]) = next() else {
         panic!("a broken stream reads as something else");
      };
      assert!(matches!(next(), Next::End));
      assert_eq!(body, b"a");
      let why = unsafe { super::super::memory::read(ptr::with_exposed_provenance(start), len) };
      assert_eq!(why, b"why");
      drop(Boxed(source));
   }
}
