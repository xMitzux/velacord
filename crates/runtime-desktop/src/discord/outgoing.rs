mod flights;
mod shared;

use std::{
   ffi::c_void,
   mem::MaybeUninit,
   ptr,
   slice,
   sync::{
      Condvar,
      Mutex,
      OnceLock,
      PoisonError,
      atomic::{
         AtomicUsize,
         Ordering,
      },
   },
   time::Duration,
};

use phoenix_runtime::{
   discord::{
      DiscordError,
      api_path,
   },
   fetch::{
      LIMIT,
      Response,
   },
};
use phoenix_sigs::{
   Found,
   locate::http::{
      self,
      HttpTransport,
      RequestExtras,
      RequestLayout,
   },
};

use self::shared::{
   Shared,
   counter,
   data_offset,
};
use super::{
   bytes::Bytes,
   headers::{
      self,
      Header,
      HeaderMap,
      Headers,
   },
   host_allocator,
   memory::{
      Blocks,
      ObjectTable,
      RawVec,
   },
   replies::{
      self,
      Replies,
      Streamed,
      StreamedFn,
   },
   request::{
      Body,
      METHODS,
      Method,
      Request,
      Sent,
   },
};
use crate::{
   detour::function_at,
   gpui,
   located::{
      self,
      LazyIndex,
   },
   switches::locked,
};

type CurrentFn = unsafe fn() -> Entered;
type EnterFn = unsafe fn(*const Handle) -> Entered;
type DropReplyFn = unsafe fn(*mut Streamed);
type Handle = [usize; 2];

#[repr(C)]
struct Entered([MaybeUninit<usize>; 3]);

impl Entered {
   const NO_RUNTIME: usize = 2;
   const NOT_ENTERED: usize = usize::MAX;

   const fn tag(&self) -> usize {
      unsafe { self.0[0].assume_init() }
   }
}

struct Transport {
   current:    CurrentFn,
   enter:      EnterFn,
   poll:       StreamedFn,
   drop_reply: DropReplyFn,
   status:     usize,
   table:      usize,
   layout:     RequestLayout,
   extras:     RequestExtras,
}

#[derive(Clone, Copy)]
struct Copied {
   redirect: [usize; 3],
   timeouts: [usize; 6],
   ids:      [usize; 3],
   flags:    usize,
}

struct Example {
   credential: String,
   client:     Shared,
   policy:     Option<Shared>,
   copied:     Copied,
   sensitive:  Vec<String>,
}

const MOST_EXAMPLES: usize = 16;
const FIRST_NUMBER: usize = 1 << 48;
const START_PATIENCE: Duration = Duration::from_secs(15);

static TRANSPORT: OnceLock<Result<Transport, String>> = OnceLock::new();
static STOPPED: OnceLock<String> = OnceLock::new();
static HANDLE: OnceLock<Handle> = OnceLock::new();
static EXAMPLES: Mutex<Vec<Example>> = Mutex::new(Vec::new());
static NEW_EXAMPLE: Condvar = Condvar::new();
static NUMBER: AtomicUsize = AtomicUsize::new(FIRST_NUMBER);

pub fn install(ix: &LazyIndex<'_>, found: &HttpTransport) {
   let transport = Transport::find(ix, found);
   if let Err(why) = &transport {
      log::warn!("discord desktop: plugin requests fail: {why}");
   }
   TRANSPORT.get_or_init(|| transport);
}

impl Transport {
   fn find(ix: &LazyIndex<'_>, found: &HttpTransport) -> Found<Self> {
      let Some(Replies::Streamed { poll, status }) = replies::known() else {
         return Err("its responses are not read as streamed".to_owned());
      };
      let (alloc, dealloc) = host_allocator();
      let allocates = alloc.is_some() || gpui::alloc_or_oom_addr().is_some();
      if dealloc.is_none() || !allocates {
         return Err("Discord's allocator is not located".to_owned());
      }
      let requests = located::get("http::plugin_requests", || http::plugin_requests(ix, found))?;
      Ok(Self {
         current: function_at(requests.context.try_current),
         enter: function_at(requests.context.try_set_current),
         poll,
         drop_reply: function_at(requests.drop_response),
         status,
         table: requests.transport,
         layout: found.request,
         extras: requests.extras,
      })
   }

   fn known() -> Result<&'static Self, String> {
      if let Some(why) = STOPPED.get() {
         return Err(why.clone());
      }
      let unhooked = "Discord's HTTP transport is not hooked";
      let transport = TRANSPORT.get().ok_or(unhooked)?;
      transport.as_ref().map_err(Clone::clone)
   }

   fn handle(&self) -> Option<Handle> {
      let entered = unsafe { (self.current)() };
      let tag = entered.tag();
      (tag != Entered::NO_RUNTIME).then(|| [tag, unsafe { entered.0[1].assume_init() }])
   }

   fn enter(&self) -> Result<(), String> {
      let handle = HANDLE
         .get()
         .ok_or("no request of Discord's has run on its runtime yet")?;
      let entered = unsafe { (self.enter)(handle) };
      if entered.tag() == Entered::NOT_ENTERED {
         return Err("Discord's runtime context is gone on this thread".to_owned());
      }
      Ok(())
   }
}

fn give_back([_, shared]: Handle) {
   counter(shared).fetch_sub(1, Ordering::Release);
}

fn credential(headers: &Headers) -> Option<&str> {
   let mut headers = headers.iter();
   let (_, value) = headers.find(|(name, _)| name.eq_ignore_ascii_case("authorization"))?;
   Some(value)
}

impl Copied {
   unsafe fn from(request: *const c_void, extras: RequestExtras) -> Self {
      unsafe fn words<const N: usize>(request: *const c_void, at: usize) -> [usize; N] {
         unsafe { request.byte_add(at).cast::<[usize; N]>().read_unaligned() }
      }
      unsafe {
         let [flags] = words(request, extras.flags);
         Self {
            redirect: words(request, extras.redirect),
            timeouts: words(request, extras.timeouts),
            ids: words(request, extras.ids),
            flags,
         }
      }
   }

   unsafe fn policy(&self) -> Option<Option<Shared>> {
      const NOTHING: usize = u32::MAX as usize;
      let [kind, inner, table] = self.redirect;
      match kind & 0xFFFF_FFFF {
         2 => unsafe { Shared::join(inner, table) }.map(Some),
         0 | 1 | NOTHING => Some(None),
         _ => None,
      }
   }
}

pub unsafe fn learn(
   client: *const c_void,
   place: *const c_void,
   request: &Request<'_>,
   sent: &Sent<'_>,
) {
   let Ok(transport) = Transport::known() else {
      return;
   };
   let path = api_path(&sent.url).and_then(|path| path.split('?').next());
   let (Some(path), Some(credential)) = (path, credential(&sent.headers)) else {
      return;
   };
   let extras = transport.extras;
   let word = |at: usize| unsafe { place.byte_add(at).cast::<usize>().read_unaligned() };
   if path == "/science" || word(extras.route) == 0 || word(extras.label) != 0 {
      return;
   }
   if HANDLE.get().is_none() {
      let Some(handle) = transport.handle() else {
         return;
      };
      if HANDLE.set(handle).is_err() {
         give_back(handle);
      }
   }
   let copied = unsafe { Copied::from(place, extras) };
   let align = unsafe { ObjectTable::at(ptr::with_exposed_provenance(transport.table)) }.align;
   let inner = client.addr().wrapping_sub(data_offset(align));
   let join = || unsafe { Shared::join(inner, transport.table) };
   let reads = sent.method.eq_ignore_ascii_case("GET");
   let mut examples = locked(&EXAMPLES);
   if let Some(example) = examples
      .iter_mut()
      .find(|example| example.credential == credential)
   {
      if example.client.inner != inner
         && let Some(client) = join()
      {
         example.client = client;
      }
      if reads {
         let redirect = example.copied.redirect;
         example.copied = Copied { redirect, ..copied };
      }
      return;
   }
   if !reads {
      return;
   }
   let Some(policy) = (unsafe { copied.policy() }) else {
      return;
   };
   let Some(client) = join() else {
      return;
   };
   if examples.len() >= MOST_EXAMPLES {
      examples.remove(0);
   }
   examples.push(Example {
      credential: credential.to_owned(),
      client,
      policy,
      copied,
      sensitive: unsafe { request.headers.sensitive() },
   });
   drop(examples);
   NEW_EXAMPLE.notify_all();
}

pub fn send(
   method: &str,
   url: &str,
   headers: Headers,
   body: Vec<u8>,
) -> Result<Response, DiscordError> {
   let path = api_path(url).unwrap_or(url).to_owned();
   let failed = |message: String| {
      DiscordError::Network {
         path: path.clone(),
         message,
      }
   };
   let transport = Transport::known().map_err(|why| {
      DiscordError::Network {
         path:    String::new(),
         message: format!("Discord's API transport is unavailable to plugins: {why}"),
      }
   })?;
   if let Some(handle) = transport.handle() {
      give_back(handle);
      let why = "sent from one of Discord's own threads, which must never wait on it";
      return Err(failed(why.to_owned()));
   }
   let own = credential(&headers)
      .ok_or(DiscordError::NoSession)?
      .to_owned();
   let find = |examples: &[Example]| {
      let mut examples = examples.iter();
      examples.position(|example| example.credential == own)
   };
   let is_missing =
      |examples: &mut Vec<Example>| HANDLE.get().is_none() || find(examples).is_none();
   let waited = NEW_EXAMPLE.wait_timeout_while(locked(&EXAMPLES), START_PATIENCE, is_missing);
   let (examples, _) = waited.unwrap_or_else(PoisonError::into_inner);
   if HANDLE.get().is_none() {
      let why = "Discord's runtime hasn't sent a request of its own yet";
      return Err(failed(why.to_owned()));
   }
   let example = find(&examples).ok_or(DiscordError::NoSession)?;
   let outgoing = Outgoing::like(&examples[example], method, url, headers, body);
   drop(examples);
   flights::fly(outgoing.map_err(failed)?).map_err(|failure| {
      match failure {
         Failure::Timeout => DiscordError::Timeout { path: path.clone() },
         Failure::Other(why) => failed(why),
      }
   })
}

enum Failure {
   Timeout,
   Other(String),
}

impl<T: Into<String>> From<T> for Failure {
   fn from(why: T) -> Self {
      Self::Other(why.into())
   }
}

struct Outgoing {
   client:  Shared,
   policy:  Option<Shared>,
   copied:  Copied,
   method:  u8,
   url:     String,
   path:    String,
   headers: Headers,
   entries: Vec<Header>,
   body:    Vec<u8>,
}

impl Outgoing {
   fn like(
      example: &Example,
      method: &str,
      url: &str,
      headers: Headers,
      body: Vec<u8>,
   ) -> Result<Self, String> {
      let number = METHODS
         .iter()
         .position(|known| known.eq_ignore_ascii_case(method));
      let method = number
         .and_then(|number| u8::try_from(number).ok())
         .ok_or_else(|| format!("{method} is not a method Discord's client sends"))?;
      let path = api_path(url).ok_or("not an API URL")?.to_owned();
      if body.len() > LIMIT {
         return Err(format!("the body is larger than {LIMIT} bytes"));
      }
      let headers = in_discords_order(headers);
      if headers.len() > headers::MOST {
         return Err(format!("more than {} headers", headers::MOST));
      }
      let entries = headers
         .iter()
         .map(|(name, value)| Header::new(name, value, example.sensitive.contains(name)))
         .collect::<Result<_, _>>()?;
      let again = |shared: &Shared| {
         shared
            .again()
            .ok_or("Discord's transport or redirect policy reads as freed")
      };
      let mut copied = example.copied;
      copied.ids[1] = NUMBER.fetch_add(1, Ordering::Relaxed);
      Ok(Self {
         client: again(&example.client)?,
         policy: example.policy.as_ref().map(again).transpose()?,
         copied,
         method,
         url: url.to_owned(),
         path,
         headers,
         entries,
         body,
      })
   }

   fn write(&mut self, transport: &Transport) -> Result<Vec<usize>, String> {
      let Transport { layout, extras, .. } = *transport;
      let mut blocks = Blocks::default();
      let url = blocks.copy(self.url.as_bytes())?;
      let route = route(&self.path);
      let route_block = blocks.shared_text(&route)?;
      let map = HeaderMap::build(&self.entries, &mut blocks)?;
      blocks.hand_over();
      if let Some(policy) = self.policy.take() {
         policy.hand_over();
      }
      let mut request = vec![0_usize; layout.bytes.div_ceil(size_of::<usize>())];
      let place = request.as_mut_ptr().cast::<c_void>();
      let words = |at: usize, words: &[usize]| {
         let count = words.len();
         unsafe {
            let to = slice::from_raw_parts_mut(place.byte_add(at).cast::<usize>(), count);
            to.copy_from_slice(words);
         }
      };
      words(extras.redirect, &self.copied.redirect);
      words(extras.timeouts, &self.copied.timeouts);
      words(extras.ids, &self.copied.ids);
      words(extras.flags, &[self.copied.flags]);
      words(extras.route, &[
         route_block.expose_provenance(),
         route.len(),
      ]);
      let body = if self.body.is_empty() {
         Body::new(layout.body.empty, Bytes::number(0))
      } else {
         Body::new(layout.body.filled(), Bytes::new(self.body.clone()))
      };
      let url = RawVec {
         cap: self.url.len(),
         ptr: url,
         len: self.url.len(),
      };
      unsafe {
         place.cast::<HeaderMap>().write(map);
         place.byte_add(layout.body.at).cast::<Body>().write(body);
         place.byte_add(layout.url).cast::<RawVec>().write(url);
         let method = Method::known(self.method);
         place.byte_add(layout.method).cast::<Method>().write(method);
      }
      Ok(request)
   }
}

fn in_discords_order(headers: Headers) -> Headers {
   let mut ordered = Headers::with_capacity(headers.len());
   for (name, value) in headers {
      let name = name.to_ascii_lowercase();
      ordered.retain(|(earlier, _)| *earlier != name);
      ordered.push((name, value));
   }
   ordered.sort_by_key(|(name, _)| {
      match name.as_str() {
         "content-type" => 1,
         "cookie" => 2,
         _ => 0,
      }
   });
   ordered
}

fn route(path: &str) -> String {
   let path = path.split(['?', '#']).next().unwrap_or(path);
   let parts = path.split('/').map(|part| {
      let is_id = !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
      if is_id { ":id" } else { part }
   });
   Vec::from_iter(parts).join("/")
}

#[cfg(test)]
mod tests {
   use super::{
      flights::tests::{
         client,
         table,
         transport,
      },
      *,
   };
   use crate::{
      discord::{
         memory,
         tests::with_blocks,
      },
      host::tests::open_bytes,
   };

   const URL: &str = "https://discord.com/api/v9";

   fn example() -> Example {
      Example {
         credential: "a.b.c".to_owned(),
         client:     client(),
         policy:     None,
         copied:     Copied {
            redirect: [1, 2, 3],
            timeouts: [4, 5, 6, 7, 8, 9],
            ids:      [10, 11, 12],
            flags:    13,
         },
         sensitive:  vec!["authorization".to_owned()],
      }
   }

   fn outgoing(body: &str) -> Outgoing {
      let headers = headers([
         ("Authorization", "a.b.c"),
         ("x-own", "1"),
         ("Accept", "*/*"),
      ]);
      let url = format!("{URL}/channels/42/messages?limit=1");
      Outgoing::like(&example(), "patch", &url, headers, body.as_bytes().to_vec()).unwrap()
   }

   #[test]
   fn a_request_is_written_as_discord_reads_it() {
      let transport = transport();
      let extras = transport.extras;
      let mut outgoing = outgoing("{}");
      let mut written = with_blocks(usize::MAX, || outgoing.write(&transport)).unwrap();
      let place = written.as_mut_ptr().cast::<c_void>();
      let request = unsafe { Request::at(place, transport.layout) };
      let sent = unsafe { request.read() };
      assert_eq!((&*sent.method, sent.body), ("PATCH", &b"{}"[..]));
      assert_eq!(sent.url, format!("{URL}/channels/42/messages?limit=1"));
      let expected = headers([
         ("authorization", "a.b.c"),
         ("x-own", "1"),
         ("accept", "*/*"),
      ]);
      assert_eq!(sent.headers, expected);
      assert_eq!(unsafe { request.headers.sensitive() }, ["authorization"]);
      let copied = unsafe { Copied::from(place, extras) };
      assert_eq!(
         (copied.redirect, copied.timeouts),
         ([1, 2, 3], [4, 5, 6, 7, 8, 9])
      );
      assert_eq!((copied.ids[0], copied.ids[2], copied.flags), (10, 12, 13));
      assert!(copied.ids[1] >= FIRST_NUMBER);
      let [route, len] = unsafe {
         place
            .byte_add(extras.route)
            .cast::<[usize; 2]>()
            .read_unaligned()
      };
      let text = "/channels/:id/messages";
      assert_eq!(
         [counter(route), counter(route + 8)].map(|count| count.load(Ordering::Relaxed)),
         [1; 2]
      );
      let route = unsafe { memory::read(ptr::with_exposed_provenance(route + 16), len) };
      assert_eq!(route, text.as_bytes());
   }

   #[test]
   fn an_empty_body_is_none_at_all() {
      let transport = transport();
      let mut written = with_blocks(usize::MAX, || outgoing("").write(&transport)).unwrap();
      let place = written.as_mut_ptr().cast::<c_void>();
      let body = unsafe { &*place.byte_add(transport.layout.body.at).cast::<Body>() };
      assert_eq!(body.tag, transport.layout.body.empty);
      assert_eq!(body.bytes.as_number(), Some(0));
   }

   #[test]
   fn what_was_taken_is_given_back_when_discord_has_no_memory_left() {
      for blocks in 0..4 {
         let written = with_blocks(blocks, || outgoing("{}").write(&transport()));
         assert_eq!(written.unwrap_err(), "Discord's allocator gave nothing");
         assert_eq!(open_bytes(), 0, "after {blocks} blocks");
      }
   }

   #[test]
   fn what_discord_would_not_send_is_refused() {
      let refused = |method: &str, url: &str, headers: Headers, body: usize| {
         Outgoing::like(&example(), method, url, headers, vec![0; body])
            .map(|_| ())
            .unwrap_err()
      };
      let url = format!("{URL}/users/@me");
      let many = (0..=headers::MOST).map(|at| (format!("x-{at}"), String::new()));
      for (why, expected) in [
         (
            refused("LIST", &url, Headers::new(), 0),
            "LIST is not a method Discord's client sends",
         ),
         (
            refused("GET", "https://example.com/", Headers::new(), 0),
            "not an API URL",
         ),
         (
            refused("GET", &url, Headers::new(), LIMIT + 1),
            "the body is larger than",
         ),
         (
            refused("GET", &url, many.collect(), 0),
            "more than 256 headers",
         ),
         (
            refused("GET", &url, headers([("a b", "")]), 0),
            "\"a b\" is not a header name",
         ),
      ] {
         assert!(why.starts_with(expected), "{why}");
      }
   }

   #[test]
   fn a_policy_is_counted_once_for_each_request() {
      let policy = client();
      let owners = || counter(policy.inner).load(Ordering::SeqCst);
      let kept = unsafe {
         Copied::policy(&Copied {
            redirect: [2, policy.inner, table()],
            ..example().copied
         })
      };
      assert_eq!(owners(), 3);
      let example = Example {
         policy: kept.unwrap(),
         ..example()
      };
      let url = format!("{URL}/users/@me");
      let send = || Outgoing::like(&example, "GET", &url, Headers::new(), Vec::new()).unwrap();
      let mut outgoing = send();
      assert_eq!(owners(), 4);
      drop(send());
      assert_eq!(owners(), 4);
      with_blocks(usize::MAX, || outgoing.write(&transport())).unwrap();
      drop(outgoing);
      assert_eq!(owners(), 4);
   }

   fn headers<const N: usize>(headers: [(&str, &str); N]) -> Headers {
      headers
         .map(|(name, value)| (name.to_owned(), value.to_owned()))
         .into()
   }

   #[test]
   fn headers_go_out_in_discords_order() {
      let ordered = in_discords_order(headers([
         ("Cookie", "a"),
         ("X-One", "1"),
         ("Content-Type", "text"),
         ("accept", "*"),
         ("x-one", "2"),
      ]));
      let expected = headers([
         ("accept", "*"),
         ("x-one", "2"),
         ("content-type", "text"),
         ("cookie", "a"),
      ]);
      assert_eq!(ordered, expected);
   }

   #[test]
   fn ids_do_not_show_in_a_route() {
      for (path, expected) in [
         (
            "/channels/42/messages/7?limit=5",
            "/channels/:id/messages/:id",
         ),
         ("/users/@me#x", "/users/@me"),
         ("/guilds//4a", "/guilds//4a"),
      ] {
         assert_eq!(route(path), expected);
      }
   }

   #[test]
   fn the_credential_is_the_authorization_header() {
      let with = headers([("accept", "*"), ("Authorization", "a.b.c")]);
      assert_eq!(credential(&with), Some("a.b.c"));
      assert_eq!(credential(&headers([("accept", "*")])), None);
   }

   #[test]
   fn only_known_redirect_policies_are_copied() {
      let copied = |redirect| {
         Copied {
            redirect,
            timeouts: [0; 6],
            ids: [0; 3],
            flags: 0,
         }
      };
      let policy = |redirect| unsafe { copied(redirect).policy() }.map(|policy| policy.is_some());
      assert_eq!(policy([0, 1, 1]), Some(false));
      assert_eq!(policy([0xFFFF_FFFF, 1, 1]), Some(false));
      assert_eq!(policy([2, 0, 8]), None);
      assert_eq!(policy([3, 0, 0]), None);
   }
}
