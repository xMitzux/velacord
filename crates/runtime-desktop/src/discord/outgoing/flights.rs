use std::{
   ffi::c_void,
   mem,
   ptr,
   str,
   sync::{
      Arc,
      Mutex,
      OnceLock,
      atomic::{
         AtomicUsize,
         Ordering,
      },
      mpsc::{
         self,
         RecvTimeoutError,
         SyncSender,
      },
   },
   task::{
      Context,
      Wake,
      Waker,
   },
   thread::{
      self,
      JoinHandle,
      Thread,
   },
   time::{
      Duration,
      Instant,
   },
};

use phoenix_runtime::{
   discord::TIMEOUT,
   fetch::{
      LIMIT,
      Response,
   },
   traffic,
};
use phoenix_sigs::locate::http::{
   ERROR_AT,
   ERROR_KIND,
};

use super::{
   DropReplyFn,
   Failure,
   Outgoing,
   STOPPED,
   Transport,
   shared::Shared,
};
use crate::{
   discord::{
      SEND,
      headers::Headers,
      memory::{
         self,
         Boxed,
         Object,
         VecParts,
      },
      replies::{
         Next,
         Streamed,
         read_next,
      },
      request::METHODS,
   },
   switches::locked,
};

type Answer = Result<Response, Failure>;

const SEATS: usize = 64;
const GRACE: Duration = Duration::from_secs(5);
const LONGEST_ERROR: usize = 1 << 20;
const KINDS: u8 = 64;
const FAILED: &str = "Discord's transport failed the request";

static TAKEN: AtomicUsize = AtomicUsize::new(0);
static JOBS: Mutex<Vec<Job>> = Mutex::new(Vec::new());

struct Seat;

impl Seat {
   fn take() -> Option<Self> {
      let more = |taken| (taken < SEATS).then_some(taken + 1);
      let taken = TAKEN.try_update(Ordering::AcqRel, Ordering::Acquire, more);
      taken.ok().map(|_| Self)
   }
}

impl Drop for Seat {
   fn drop(&mut self) {
      TAKEN.fetch_sub(1, Ordering::AcqRel);
   }
}

struct Job {
   outgoing: Outgoing,
   reply:    Reply,
}

struct Reply(SyncSender<Answer>);

impl Reply {
   fn give(&self, answer: Answer) {
      if self.0.send(answer).is_err() {
         log::debug!("discord desktop: nobody waits for a plugin request's answer any more");
      }
   }
}

pub fn fly(outgoing: Outgoing) -> Answer {
   let seat = Seat::take().ok_or("too many plugin requests are already waiting on Discord")?;
   let worker = worker()?;
   let (reply, answer) = mpsc::sync_channel(1);
   locked(&JOBS).push(Job {
      outgoing,
      reply: Reply(reply),
   });
   worker.unpark();
   let answer = answer.recv_timeout(TIMEOUT + GRACE);
   drop(seat);
   answer.unwrap_or_else(|why| {
      Err(match why {
         RecvTimeoutError::Timeout => Failure::Timeout,
         RecvTimeoutError::Disconnected => gone(),
      })
   })
}

fn gone() -> Failure {
   "the request thread is gone".into()
}

fn worker() -> Result<&'static Thread, Failure> {
   static WORKER: OnceLock<Result<JoinHandle<()>, String>> = OnceLock::new();
   let worker = WORKER.get_or_init(|| {
      let named = thread::Builder::new().name("velacord-discord-http".to_owned());
      named.spawn(work).map_err(|err| err.to_string())
   });
   match worker {
      Ok(worker) if worker.is_finished() => Err(gone()),
      Ok(worker) => Ok(worker.thread()),
      Err(why) => Err(why.as_str().into()),
   }
}

struct Unpark(Thread);

impl Wake for Unpark {
   fn wake(self: Arc<Self>) {
      self.0.unpark();
   }

   fn wake_by_ref(self: &Arc<Self>) {
      self.0.unpark();
   }
}

fn work() {
   let transport = Transport::known().and_then(|transport| {
      transport.enter()?;
      Ok(transport)
   });
   match &transport {
      Ok(_) => log::info!("discord desktop: plugin requests run on Discord's runtime"),
      Err(why) => log::error!("discord desktop: plugin requests can't run: {why}"),
   }
   let waker = Waker::from(Arc::new(Unpark(thread::current())));
   let mut flights = Vec::<Flight>::new();
   loop {
      let jobs = mem::take(&mut *locked(&JOBS));
      match &transport {
         Ok(transport) => {
            flights.extend(
               jobs
                  .into_iter()
                  .filter_map(|job| Flight::start(transport, job)),
            );
            flights.retain_mut(|flight| !flight.lands(transport, &waker));
         },
         Err(why) => {
            for job in jobs {
               job.reply.give(Err(why.as_str().into()));
            }
         },
      }
      match flights.iter().map(Flight::left).min() {
         Some(left) => thread::park_timeout(left),
         None => thread::park(),
      }
   }
}

struct Held {
   reply: Box<Streamed>,
   end:   DropReplyFn,
}

impl Drop for Held {
   fn drop(&mut self) {
      unsafe { (self.end)(&raw mut *self.reply) };
   }
}

enum Stage {
   Sending(Boxed),
   Reading {
      _reply:  Held,
      stream:  Object,
      status:  u16,
      headers: Headers,
      body:    Vec<u8>,
   },
}

struct Flight {
   stage:   Stage,
   _client: Shared,
   reply:   Reply,
   since:   Instant,
   logged:  Option<u64>,
}

impl Flight {
   fn start(transport: &Transport, job: Job) -> Option<Self> {
      let Job {
         mut outgoing,
         reply,
      } = job;
      let mut request = match outgoing.write(transport) {
         Ok(request) => request,
         Err(why) => {
            reply.give(Err(why.into()));
            return None;
         },
      };
      let Outgoing {
         client,
         method,
         path,
         headers,
         body,
         ..
      } = outgoing;
      let logged = traffic::start(METHODS[usize::from(method)], &path, &headers, &body);
      if let Some(logged) = logged {
         traffic::sent_for_plugin(logged);
      }
      let place = request.as_mut_ptr().cast();
      let future = unsafe { SEND.function()(ptr::with_exposed_provenance(client.data()), place) };
      Some(Self {
         stage: Stage::Sending(Boxed(future)),
         _client: client,
         reply,
         since: Instant::now(),
         logged,
      })
   }

   fn left(&self) -> Duration {
      TIMEOUT.saturating_sub(self.since.elapsed())
   }

   fn lands(&mut self, transport: &Transport, waker: &Waker) -> bool {
      let answer = if self.left().is_zero() {
         Some(Err(Failure::Timeout))
      } else {
         self.poll(transport, waker)
      };
      let Some(answer) = answer else {
         return false;
      };
      if let Some(logged) = self.logged {
         let answered = answer.as_ref().ok();
         let (status, body) =
            answered.map_or((0, &[][..]), |answer| (answer.status, &answer.body[..]));
         traffic::finish(logged, status, body, self.since.elapsed());
      }
      self.reply.give(answer);
      true
   }

   fn poll(&mut self, transport: &Transport, waker: &Waker) -> Option<Answer> {
      let mut cx = Context::from_waker(waker);
      let cx = (&raw mut cx).cast::<c_void>();
      loop {
         match &mut self.stage {
            Stage::Sending(future) => {
               let reply = Box::new(unsafe { (transport.poll)(future.0.data, cx) });
               match reply.tag {
                  Streamed::WAITING => return None,
                  Streamed::FAILED => {
                     let error = ptr::from_ref(&*reply).cast::<u8>();
                     return Some(Err(unsafe { failure(error.add(ERROR_AT)) }));
                  },
                  _ => {},
               }
               let headers = unsafe { reply.headers().read() };
               if let Some(logged) = self.logged {
                  traffic::response_headers(logged, &headers);
               }
               let (stream, status) = (reply.stream(), unsafe { reply.status(transport.status) });
               let held = Held {
                  reply,
                  end: transport.drop_reply,
               };
               let Some(stream) = stream else {
                  return Some(Err("the response's body isn't a stream".into()));
               };
               self.stage = Stage::Reading {
                  _reply: held,
                  stream,
                  status,
                  headers,
                  body: Vec::new(),
               };
            },
            Stage::Reading {
               stream,
               status,
               headers,
               body,
               ..
            } => {
               match unsafe { read_next(*stream, cx, body) } {
                  Next::Waiting => return None,
                  Next::Chunk if body.len() > LIMIT => {
                     return Some(Err(format!("larger than {LIMIT} bytes").into()));
                  },
                  Next::Chunk => {},
                  Next::End => {
                     return Some(Ok(Response {
                        status:  (*status).into(),
                        headers: mem::take(headers),
                        body:    mem::take(body),
                     }));
                  },
                  Next::Failed(error) => {
                     return Some(Err(unsafe { failure(error.as_ptr().cast()) }));
                  },
               }
            },
         }
      }
   }
}

unsafe fn failure(error: *const u8) -> Failure {
   match unsafe { take_error(error) } {
      Ok(said) if said.is_empty() => FAILED.into(),
      Ok(said) => format!("{FAILED}: {said}").into(),
      Err(why) => {
         log::error!("discord desktop: plugin requests stop: {why}");
         STOPPED.get_or_init(|| why);
         FAILED.into()
      },
   }
}

unsafe fn take_error(error: *const u8) -> Result<String, String> {
   let (text, kind) = unsafe {
      (
         error.cast::<VecParts>().read_unaligned(),
         error.add(ERROR_KIND).read(),
      )
   };
   let VecParts { cap, ptr, len } = text;
   if cap > LONGEST_ERROR || len > cap || (cap > 0 && ptr.is_null()) || kind >= KINDS {
      return Err(format!(
         "an error of its transport doesn't read as a message (capacity {cap}, length {len}, kind \
          {kind})"
      ));
   }
   let said = str::from_utf8(unsafe { text.read() })
      .map_err(|_| "an error of its transport holds a message that isn't UTF-8".to_owned())?
      .to_owned();
   unsafe { memory::free(ptr, cap, 1) };
   Ok(said)
}

#[cfg(test)]
pub mod tests {
   use std::{
      cell::{
         Cell,
         RefCell,
      },
      sync::mpsc::Receiver,
   };

   use phoenix_sigs::locate::http::RequestOptions;

   use super::*;
   use crate::discord::{
      outgoing::Entered,
      replies::tests::{
         STATUS,
         chunk,
         over,
         waiting,
      },
      request::tests::LAYOUT,
   };

   thread_local! {
      static REPLIES: RefCell<Vec<Streamed>> = const { RefCell::new(Vec::new()) };
      static ENDED: Cell<usize> = const { Cell::new(0) };
   }

   unsafe fn reply(_: *mut c_void, _: *mut c_void) -> Streamed {
      REPLIES.with_borrow_mut(|replies| replies.remove(0))
   }

   unsafe fn end(_: *mut Streamed) {
      ENDED.set(ENDED.get() + 1);
   }

   unsafe fn nowhere() -> Entered {
      unreachable!("a flight never asks for the runtime")
   }

   unsafe fn no_entry(_: *const [usize; 2]) -> Entered {
      unreachable!("a flight never enters the runtime")
   }

   static TABLE: [usize; 3] = [0, 0, 8];

   pub fn table() -> usize {
      TABLE.as_ptr().expose_provenance()
   }

   pub fn client() -> Shared {
      let counts = Box::leak(Box::new([1_usize, 1, 0]));
      unsafe { Shared::join(counts.as_mut_ptr().expose_provenance(), table()) }.unwrap()
   }

   pub fn transport() -> Transport {
      Transport {
         current:    nowhere,
         enter:      no_entry,
         poll:       reply,
         drop_reply: end,
         status:     STATUS,
         table:      table(),
         layout:     LAYOUT,
         extras:     RequestOptions::of(LAYOUT).unwrap(),
      }
   }

   fn flight(replies: Vec<Streamed>) -> (Flight, Receiver<Answer>) {
      REPLIES.set(replies);
      let (reply, answer) = mpsc::sync_channel(1);
      let future = Object {
         data:  ptr::null_mut(),
         table: ptr::null(),
      };
      let flight = Flight {
         stage:   Stage::Sending(Boxed(future)),
         _client: client(),
         reply:   Reply(reply),
         since:   Instant::now(),
         logged:  None,
      };
      (flight, answer)
   }

   fn said(answer: &Receiver<Answer>) -> String {
      match answer.try_recv() {
         Ok(Err(Failure::Other(why))) => why,
         Ok(Err(Failure::Timeout)) => "timeout".to_owned(),
         Ok(Ok(response)) => String::from_utf8(response.body).unwrap(),
         Err(_) => "nothing".to_owned(),
      }
   }

   #[test]
   fn an_answer_arrives_piece_by_piece() {
      let items = vec![chunk("one "), waiting(), chunk("two"), over()];
      let (whole, ended) = Streamed::with(207, items);
      let (mut not_yet, _) = Streamed::with(0, Vec::new());
      not_yet.tag = Streamed::WAITING;
      let (mut flight, answer) = flight(vec![not_yet, whole]);
      let transport = transport();
      let mut lands = || flight.lands(&transport, Waker::noop());
      assert!(!lands());
      assert!(!lands());
      assert!(answer.try_recv().is_err());
      assert!(lands());
      let Ok(Ok(response)) = answer.try_recv() else {
         panic!("no answer");
      };
      assert_eq!(
         (response.status, &response.body[..]),
         (207, &b"one two"[..])
      );
      assert!(response.headers.is_empty());
      assert_eq!((ENDED.get(), ended.get()), (0, 0));
      drop(flight);
      assert_eq!(ENDED.get(), 1);
   }

   #[test]
   fn a_failed_request_says_why() {
      let text = "connection reset";
      let error = [text.len(), text.as_ptr().expose_provenance(), text.len(), 3];
      for (error, expected) in [
         ([0, 1, 0, 0], FAILED.to_owned()),
         (error, format!("{FAILED}: {text}")),
      ] {
         let (mut flight, answer) = flight(vec![Streamed::failed(error)]);
         assert!(flight.lands(&transport(), Waker::noop()));
         assert_eq!(said(&answer), expected);
         assert_eq!(ENDED.get(), 0);
      }
   }

   #[test]
   fn a_body_that_is_no_stream_is_refused() {
      let (mut flight, answer) = flight(vec![Streamed::without_stream()]);
      assert!(flight.lands(&transport(), Waker::noop()));
      assert_eq!(said(&answer), "the response's body isn't a stream");
      assert_eq!(ENDED.get(), 1);
   }

   #[test]
   fn a_request_gives_up_in_time() {
      let (mut flight, answer) = flight(Vec::new());
      flight.since = Instant::now().checked_sub(TIMEOUT).unwrap();
      assert!(flight.lands(&transport(), Waker::noop()));
      assert_eq!(said(&answer), "timeout");
   }

   #[test]
   fn errors_read_as_discord_lays_them_out() {
      let text = "connection reset";
      let at = text.as_ptr().expose_provenance();
      let taken = |words: [usize; 4]| unsafe { take_error(words.as_ptr().cast()) };
      assert_eq!(taken([text.len(), at, text.len(), 3]).as_deref(), Ok(text));
      assert_eq!(taken([0, 1, 0, 0]).as_deref(), Ok(""));
      for words in [
         [LONGEST_ERROR + 1, at, 1, 0],
         [4, at, 5, 0],
         [4, 0, 1, 0],
         [4, at, 1, usize::from(KINDS)],
      ] {
         assert!(
            taken(words)
               .unwrap_err()
               .contains("doesn't read as a message")
         );
      }
      let odd = [0xFF_u8, 0xFE];
      let words = [2, odd.as_ptr().expose_provenance(), 2, 0];
      assert!(taken(words).unwrap_err().contains("isn't UTF-8"));
   }

   #[test]
   fn seats_are_given_back() {
      let taken = Vec::from_iter((0..SEATS).map(|_| Seat::take().unwrap()));
      assert!(Seat::take().is_none());
      drop(taken);
      assert!(Seat::take().is_some());
   }
}
