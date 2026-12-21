use std::{
   cell::Cell,
   ffi::c_void,
   panic::{
      self,
      AssertUnwindSafe,
   },
   slice,
   str,
   sync::{
      LazyLock,
      Mutex,
      OnceLock,
      PoisonError,
      Weak,
      atomic::{
         AtomicBool,
         AtomicU8,
         AtomicU64,
         AtomicUsize,
         Ordering,
      },
   },
   time::{
      Duration,
      Instant,
   },
};
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use std::{
   cell::RefCell,
   rc::Rc,
};

use phoenix_hook::image::Image;
use phoenix_sigs::{
   GATEWAY_HANDLER_FIELD,
   GatewayEvent,
   GatewayHandler,
   HandlerResult,
   REST_WORDS,
   RawStr,
   index::Isa,
   registry::{
      EventId,
      GatewayRegistry,
   },
};

use crate::{
   Error,
   STATE,
   State,
   js::Before,
   wasm::{
      imports::{
         Parsed,
         Rewritten,
      },
      session::Session,
   },
};

struct Gateway {
   registry:  GatewayRegistry,
   originals: Vec<AtomicUsize>,
   hooked:    Vec<AtomicU8>,
   ok:        usize,
}

static GATEWAY: OnceLock<Gateway> = OnceLock::new();

impl Gateway {
   fn original(&self, id: EventId) -> GatewayHandler {
      let addr = self.originals[id.index()].load(Ordering::Acquire);
      unsafe { std::mem::transmute::<usize, GatewayHandler>(addr) }
   }
}

#[must_use]
pub fn entry_detour_with_fallback() -> usize {
   detour_with_fallback as *const () as usize
}

#[must_use]
pub fn handlers() -> Vec<usize> {
   let Some(gateway) = GATEWAY.get() else {
      return Vec::new();
   };
   let mut handlers: Vec<usize> = gateway
      .registry
      .iter()
      .map(|(_, entry)| entry.handler)
      .collect();
   handlers.sort_unstable();
   handlers.dedup();
   handlers
}

pub fn call_handler_through(handler: usize, trampoline: usize) {
   let Some(gateway) = GATEWAY.get() else {
      return;
   };
   for (id, entry) in gateway.registry.iter() {
      if entry.handler == handler {
         gateway.originals[id.index()].store(trampoline, Ordering::Release);
      }
   }
}
static QUEUE: Mutex<Vec<Queued>> = Mutex::new(Vec::new());
static QUEUED: AtomicBool = AtomicBool::new(false);
const DELIVERED_TTL: Duration = Duration::from_secs(60);
const WAITING_TTL: Duration = Duration::from_secs(30 * 60);

struct Queued {
   event: EventId,
   data:  String,
   at:    Instant,
   done:  Vec<usize>,
   only:  Option<u64>,
}

fn fresh(delivered: bool, age: Duration) -> bool {
   age < if delivered { DELIVERED_TTL } else { WAITING_TTL }
}

const OWNER_KNOWN: Duration = Duration::from_secs(60);
const OWNER_UNKNOWN: Duration = Duration::from_secs(5);
const MOST_STORES: usize = 16;

static OWNERS: Mutex<Vec<(usize, Option<u64>, Instant)>> = Mutex::new(Vec::new());

fn still_valid(owner: Option<u64>, age: Duration) -> bool {
   age < if owner.is_some() { OWNER_KNOWN } else { OWNER_UNKNOWN }
}

fn looked_up(store: *mut c_void) -> Option<u64> {
   let signed_in = crate::store::accounts(&crate::state()?.files_dir());
   crate::platform()?.store_owner(store, &signed_in)
}

fn account_of(store: *mut c_void) -> Option<u64> {
   let known = OWNERS
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .iter()
      .find(|(held, owner, at)| *held == store.addr() && still_valid(*owner, at.elapsed()))
      .map(|&(_, owner, _)| owner);
   if let Some(owner) = known {
      return owner;
   }
   let owner = looked_up(store);
   let mut owners = OWNERS.lock().unwrap_or_else(PoisonError::into_inner);
   owners.retain(|(held, ..)| *held != store.addr());
   if owners.len() >= MOST_STORES {
      owners.clear();
   }
   owners.push((store.addr(), owner, Instant::now()));
   owner
}

fn on_screen(store: *mut c_void) -> bool {
   let Some(front) = crate::platform().and_then(|platform| platform.session_account()) else {
      return true;
   };
   meant_for(Some(front), account_of(store))
}

fn meant_for(only: Option<u64>, account: Option<u64>) -> bool {
   match (only, account) {
      (Some(only), Some(account)) => only == account,
      _ => true,
   }
}

pub const BLOCKED_SEND_OPS: [u32; 2] = [2, 6];

#[derive(Debug, PartialEq, Eq)]
pub enum SendAction {
   Pass,
   Drop,
   Replace(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub enum ObserverAction {
   Pass,
   Drop,
   Replace(Rc<str>),
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
struct Rewrite {
   name:   String,
   data:   usize,
   action: ObserverAction,
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
thread_local! {
   static REWRITE: RefCell<Option<Rewrite>> = const { RefCell::new(None) };
}

#[must_use]
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub fn observer_action(name: &[u8], data: *const u8) -> ObserverAction {
   REWRITE.with_borrow(|rewrite| {
      match rewrite {
         Some(rewrite) if rewrite.data == data as usize && rewrite.name.as_bytes() == name => {
            rewrite.action.clone()
         },
         _ => ObserverAction::Pass,
      }
   })
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn record_rewrite(name: &str, event: &GatewayEvent, action: ObserverAction) {
   REWRITE.set(Some(Rewrite {
      name: name.to_owned(),
      data: event.data.ptr as usize,
      action,
   }));
}

pub(crate) enum SendHandler {
   Js,
   Wasm {
      session: Weak<Session>,
      tag:     u32,
   },
}

struct SendHook {
   id:      u64,
   plugin:  String,
   op:      u32,
   handler: SendHandler,
}

pub(crate) struct WasmSend {
   pub(crate) id:      u64,
   pub(crate) plugin:  String,
   pub(crate) session: Weak<Session>,
   pub(crate) tag:     u32,
}

#[derive(Default)]
pub(crate) struct MatchedSends {
   pub(crate) js:   Vec<u64>,
   pub(crate) wasm: Vec<WasmSend>,
}

static SEND_HOOKS: LazyLock<Mutex<Vec<SendHook>>> = LazyLock::new(Mutex::default);
static SEND_HOOK_COUNT: AtomicUsize = AtomicUsize::new(0);
static NEXT_SEND_HOOK_ID: AtomicU64 = AtomicU64::new(1);

pub(crate) fn register_send_hook(plugin: &str, op: u32, handler: SendHandler) -> Option<u64> {
   if BLOCKED_SEND_OPS.contains(&op) {
      return None;
   }
   let id = NEXT_SEND_HOOK_ID.fetch_add(1, Ordering::Relaxed);
   let mut list = SEND_HOOKS.lock().unwrap_or_else(PoisonError::into_inner);
   list.push(SendHook {
      id,
      plugin: plugin.to_owned(),
      op,
      handler,
   });
   SEND_HOOK_COUNT.store(list.len(), Ordering::Release);
   drop(list);
   Some(id)
}

pub fn unregister_send_hook(id: u64) {
   let mut list = SEND_HOOKS.lock().unwrap_or_else(PoisonError::into_inner);
   list.retain(|hook| hook.id != id);
   SEND_HOOK_COUNT.store(list.len(), Ordering::Release);
}

pub(crate) fn send_hook_registered(id: u64) -> bool {
   SEND_HOOKS
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .iter()
      .any(|hook| hook.id == id)
}

pub fn forget_send_hooks(plugin: &str) {
   let mut list = SEND_HOOKS.lock().unwrap_or_else(PoisonError::into_inner);
   list.retain(|hook| !(hook.plugin == plugin && matches!(hook.handler, SendHandler::Js)));
   SEND_HOOK_COUNT.store(list.len(), Ordering::Release);
}

#[must_use]
pub(crate) fn matching_send_hooks(op: u32) -> MatchedSends {
   let mut matched = MatchedSends::default();
   if SEND_HOOK_COUNT.load(Ordering::Acquire) == 0 {
      return matched;
   }
   let list = SEND_HOOKS.lock().unwrap_or_else(PoisonError::into_inner);
   for hook in list.iter().filter(|hook| hook.op == op) {
      match &hook.handler {
         SendHandler::Js => matched.js.push(hook.id),
         SendHandler::Wasm { session, tag } => {
            matched.wasm.push(WasmSend {
               id:      hook.id,
               plugin:  hook.plugin.clone(),
               session: session.clone(),
               tag:     *tag,
            });
         },
      }
   }
   drop(list);
   matched
}

#[derive(serde::Deserialize)]
struct FrameOp {
   op: u32,
}

#[must_use]
pub fn observe_send(frame_json: &str) -> SendAction {
   if SEND_HOOK_COUNT.load(Ordering::Acquire) == 0 || IN_JS.get() {
      return SendAction::Pass;
   }
   let Ok(FrameOp { op }) = serde_json::from_str::<FrameOp>(frame_json) else {
      return SendAction::Pass;
   };
   let MatchedSends { js, wasm } = matching_send_hooks(op);
   let js = if js.is_empty() {
      SendAction::Pass
   } else {
      STATE
         .get()
         .and_then(|state| {
            run_js(state, |engine| {
               Ok(engine.intercept_gateway_send(&js, op, frame_json))
            })
         })
         .unwrap_or(SendAction::Pass)
   };
   if wasm.is_empty() {
      return js;
   }
   let frame = match &js {
      SendAction::Drop => return SendAction::Drop,
      SendAction::Pass => frame_json,
      SendAction::Replace(frame) => frame,
   };
   let decided = guarded(|| crate::wasm::imports::intercept_gateway_send(&wasm, op, frame));
   match decided {
      Some(SendAction::Pass) | None => js,
      Some(action) => action,
   }
}

thread_local! {
   #[allow(
      clippy::missing_const_for_thread_local,
      reason = "fires on Android only, where the initializer is already const"
   )]
   static IN_JS: Cell<bool> = const { Cell::new(false) };
   #[allow(
      clippy::missing_const_for_thread_local,
      reason = "fires on Android only, where the initializer is already const"
   )]
   static HANDLING: Cell<Option<Handling>> = const { Cell::new(None) };
   #[allow(
      clippy::missing_const_for_thread_local,
      reason = "fires on Android only, where the initializer is already const"
   )]
   static IN_DETOUR: Cell<bool> = const { Cell::new(false) };
}

#[derive(Clone, Copy)]
struct Handling {
   rest:  [u64; REST_WORDS],
   store: *mut c_void,
   ctx:   *mut c_void,
}

pub fn swap(
   image: &Image<'static>,
   registry: GatewayRegistry,
) -> Result<&'static GatewayRegistry, Error> {
   let writes = registry
      .iter()
      .flat_map(|(_, entry)| {
         entry
            .slots
            .iter()
            .map(|&slot| (slot + GATEWAY_HANDLER_FIELD, detour as *const () as usize))
      })
      .collect::<Vec<(usize, usize)>>();
   let originals = registry
      .iter()
      .map(|(_, entry)| AtomicUsize::new(entry.handler))
      .collect();
   let hooked = registry.iter().map(|_| AtomicU8::new(0)).collect();
   let ok = registry
      .ok_word(image, Isa::HOST)
      .and_then(|word| usize::try_from(word).map_err(|err| err.to_string()))
      .map_err(Error::OkWord)?;

   GATEWAY
      .set(Gateway {
         registry,
         originals,
         hooked,
         ok,
      })
      .map_err(|_| Error::AlreadyStarted)?;
   let gateway = GATEWAY.get().expect("GATEWAY was set above");
   if let Some(kept) = gateway.registry.id(crate::wasm::imports::KEPT_EVENT) {
      gateway.hooked[kept.index()].fetch_or(Owner::Wasm as u8, Ordering::AcqRel);
   }

   let previous = unsafe { image.swap_words(&writes) }?;
   let expected = gateway
      .registry
      .iter()
      .flat_map(|(_, entry)| entry.slots.iter().map(move |_| entry));
   for (entry, found) in expected.zip(previous) {
      if found != entry.handler {
         return Err(Error::SwapConflict {
            event: entry.name.clone(),
            expected: entry.handler,
            found,
         });
      }
   }
   Ok(&gateway.registry)
}

pub fn dispatch(event: EventId, data: &str) -> Option<bool> {
   let gateway = GATEWAY
      .get()
      .expect("start swaps the registry before plugins load");
   let handling = HANDLING.get()?;
   let name = &gateway.registry.entry(event).name;
   let synthetic = GatewayEvent {
      name: RawStr {
         ptr: name.as_ptr(),
         len: name.len(),
      },
      data: RawStr {
         ptr: data.as_ptr(),
         len: data.len(),
      },
      rest: handling.rest,
   };

   let original = gateway.original(event);
   let result = unsafe { original(handling.store, &raw const synthetic, handling.ctx) };
   Some(result.is(gateway.ok))
}

pub fn event(name: &str) -> Option<EventId> {
   GATEWAY.get()?.registry.id(name)
}

pub fn original_handler(name: &str) -> Option<usize> {
   let gateway = GATEWAY.get()?;
   let id = gateway.registry.id(name)?;
   Some(gateway.registry.entry(id).handler)
}

pub fn check_optimistic_delete(channel_id: u64, message_id: u64) -> bool {
   let Some(gateway) = GATEWAY.get() else {
      return false;
   };
   let Some(id) = gateway.registry.id("MESSAGE_DELETE") else {
      return false;
   };
   let owners = gateway.owners(id);
   if owners == 0 || IN_JS.get() {
      return false;
   }
   let Some(state) = STATE.get() else {
      return false;
   };
   let json = format!("{{\"id\":\"{message_id}\",\"channel_id\":\"{channel_id}\"}}");
   matches!(
      before_all(state, owners, id, "MESSAGE_DELETE", &json).0,
      Before::Drop
   )
}

pub fn intercept(event: EventId, data: &str) -> Option<String> {
   let gateway = GATEWAY.get()?;
   let owners = gateway.owners(event);
   if owners == 0 || IN_JS.get() {
      return None;
   }
   let state = STATE.get()?;
   let name = &gateway.registry.entry(event).name;
   let (before, parsed) = before_all(state, owners, event, name, data);
   let replaced = match before {
      Before::Keep => None,
      Before::Drop => {
         log::warn!("gateway: {name} cannot be dropped, it went through");
         None
      },
      Before::Replace(json) => Some(json),
   };
   let applied = replaced.as_deref().unwrap_or(data);
   after_all(state, owners, event, name, applied, true, parsed);
   replaced
}

pub fn observe(event: EventId, data: &str) {
   if IN_DETOUR.get() || IN_JS.get() {
      return;
   }
   let Some(gateway) = GATEWAY.get() else {
      return;
   };
   let name = &gateway.registry.entry(event).name;
   let owners = gateway.owners(event);
   match STATE.get() {
      Some(state) if owners != 0 => after_all(state, owners, event, name, data, true, None),
      _ if crate::wasm::imports::keeps(name, data) => {
         guarded(|| crate::wasm::imports::keep(event, name, data));
      },
      _ => {},
   }
}

pub fn listened(event: EventId) -> bool {
   GATEWAY
      .get()
      .is_some_and(|gateway| gateway.hooked[event.index()].load(Ordering::Acquire) != 0)
}

pub fn enqueue(event: EventId, data: String) {
   enqueue_for(event, data, None);
}

pub fn enqueue_for(event: EventId, data: String, only: Option<u64>) {
   QUEUE
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .push(Queued {
         event,
         data,
         at: Instant::now(),
         done: Vec::new(),
         only,
      });
   QUEUED.store(true, Ordering::Release);
}

fn flush(gateway: &Gateway, store: *mut c_void, ctx: *mut c_void, rest: [u64; REST_WORDS]) {
   let aimed = QUEUE
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .iter()
      .any(|queued| queued.only.is_some() && !queued.done.contains(&store.addr()));
   let account = aimed.then(|| account_of(store)).flatten();
   let due = {
      let mut queue = QUEUE.lock().unwrap_or_else(PoisonError::into_inner);
      queue.retain(|queued| fresh(!queued.done.is_empty(), queued.at.elapsed()));
      QUEUED.store(!queue.is_empty(), Ordering::Release);
      queue
         .iter_mut()
         .filter(|queued| !queued.done.contains(&store.addr()) && meant_for(queued.only, account))
         .map(|queued| {
            queued.done.push(store.addr());
            (queued.event, queued.data.clone())
         })
         .collect::<Vec<_>>()
   };
   for (event, data) in due {
      let name = &gateway.registry.entry(event).name;
      let synthetic = GatewayEvent {
         name: RawStr {
            ptr: name.as_ptr(),
            len: name.len(),
         },
         data: RawStr {
            ptr: data.as_ptr(),
            len: data.len(),
         },
         rest,
      };
      let original = gateway.original(event);
      if unsafe { original(store, &raw const synthetic, ctx) }.is(gateway.ok) {
         continue;
      }
      log::warn!("Phoenix rejected a queued {name}");
   }
}

#[derive(Clone, Copy, Debug)]
pub enum Owner {
   Js   = 1,
   Wasm = 2,
}

impl Owner {
   const fn among(self, owners: u8) -> bool {
      owners & self as u8 != 0
   }
}

impl Gateway {
   fn owners(&self, event: EventId) -> u8 {
      self.hooked[event.index()].load(Ordering::Acquire)
   }
}

pub fn install(event: EventId, owner: Owner) {
   let gateway = GATEWAY
      .get()
      .expect("start swaps the registry before plugins load");
   if gateway.hooked[event.index()].fetch_or(owner as u8, Ordering::AcqRel) == 0 {
      log::info!("hooked {}", gateway.registry.entry(event).name);
   }
}

pub fn uninstall(event: EventId, owner: Owner) {
   let gateway = GATEWAY
      .get()
      .expect("start swaps the registry before plugins load");
   if gateway.hooked[event.index()].fetch_and(!(owner as u8), Ordering::AcqRel) == owner as u8 {
      log::info!("unhooked {}", gateway.registry.entry(event).name);
   }
}

fn runs_js(owners: u8) -> bool {
   Owner::Js.among(owners) || crate::js::jobs_left()
}

fn before_all(
   state: &State,
   owners: u8,
   id: EventId,
   name: &str,
   data: &str,
) -> (Before, Option<Parsed>) {
   let js = if runs_js(owners) {
      run_js(state, |engine| engine.before(id, name, data)).unwrap_or(Before::Keep)
   } else {
      Before::Keep
   };
   wasm_before(Owner::Wasm.among(owners), id, name, data, js)
}

fn wasm_before(
   wasm: bool,
   id: EventId,
   name: &str,
   data: &str,
   js: Before,
) -> (Before, Option<Parsed>) {
   let js = match js {
      Before::Drop => return (Before::Drop, None),
      Before::Keep => None,
      Before::Replace(json) => Some(json),
   };
   let rewritten = if wasm {
      guarded(|| crate::wasm::imports::before(id, name, js.as_deref().unwrap_or(data)))
         .unwrap_or(Rewritten::Kept(None))
   } else {
      Rewritten::Kept(None)
   };
   let (json, parsed) = match rewritten {
      Rewritten::Dropped => return (Before::Drop, None),
      Rewritten::Kept(parsed) => (js, parsed),
      Rewritten::Replaced(json, parsed) => (Some(json), parsed),
   };
   match json {
      Some(json) if json != data => (Before::Replace(json), parsed),
      _ => (Before::Keep, parsed),
   }
}

fn after_all(
   state: &State,
   owners: u8,
   id: EventId,
   name: &str,
   data: &str,
   ok: bool,
   parsed: Option<Parsed>,
) {
   if runs_js(owners) {
      run_js(state, |engine| engine.after(id, name, data, ok));
   }
   if Owner::Wasm.among(owners) {
      guarded(|| crate::wasm::imports::after(id, name, data, parsed));
   }
}

unsafe extern "C" fn detour(
   store: *mut c_void,
   event: *const GatewayEvent,
   ctx: *mut c_void,
) -> HandlerResult {
   let outer = IN_DETOUR.replace(true);
   let result = unsafe { run_detour(store, event, ctx, None) };
   IN_DETOUR.set(outer);
   result
}

unsafe extern "C" fn detour_with_fallback(
   store: *mut c_void,
   event: *const GatewayEvent,
   ctx: *mut c_void,
   fallback: usize,
) -> HandlerResult {
   let fallback = (fallback != 0).then(|| {
      unsafe { std::mem::transmute::<usize, GatewayHandler>(fallback) }
   });
   let outer = IN_DETOUR.replace(true);
   let result = unsafe { run_detour(store, event, ctx, fallback) };
   IN_DETOUR.set(outer);
   result
}

unsafe fn run_detour(
   store: *mut c_void,
   event: *const GatewayEvent,
   ctx: *mut c_void,
   fallback: Option<GatewayHandler>,
) -> HandlerResult {
   #[cfg(not(any(target_os = "android", target_os = "ios")))]
   REWRITE.set(None);
   let gateway = GATEWAY
      .get()
      .expect("slots point here only after GATEWAY is set");
   let event = unsafe { &*event };
   if let Some(platform) = crate::platform() {
      platform.gateway(store);
   }
   if QUEUED.load(Ordering::Acquire) {
      flush(gateway, store, ctx, event.rest);
   }
   let name = unsafe { text(event.name) };
   let data = || unsafe { text(event.data) };
   let Some((id, name)) = name.and_then(|name| Some((gateway.registry.id(name)?, name))) else {
      if let Some(fallback) = fallback {
         log::warn!("gateway event without a registry entry, forwarding to original handler");
         return unsafe { fallback(store, event, ctx) };
      }
      log::error!("gateway event without a registry entry, dropped");
      return HandlerResult::ok(gateway.ok);
   };
   if crate::remote::enabled() {
      crate::remote::record(&crate::remote::Trace::Gateway {
         event: name,
         bytes: data().map_or(0, str::len),
      });
   }
   if name == "VOICE_STATE_UPDATE"
      && let Some(data) = data()
   {
      guarded(|| crate::own_voice::seen(data));
   }
   let original = fallback.unwrap_or_else(|| gateway.original(id));
   let call = |event: &GatewayEvent| unsafe { original(store, event, ctx) };

   let owners = gateway.owners(id);
   if (owners != 0 || crate::wasm::imports::may_keep(name)) && !on_screen(store) {
      return call(event);
   }
   let (true, Some(state), false) = (owners != 0, STATE.get(), IN_JS.get()) else {
      if crate::wasm::imports::may_keep(name)
         && let Some(data) = data()
         && crate::wasm::imports::keeps(name, data)
      {
         guarded(|| crate::wasm::imports::keep(id, name, data));
      }
      return call(event);
   };
   let Some(data) = data() else {
      return call(event);
   };
   HANDLING.set(Some(Handling {
      store,
      ctx,
      rest: event.rest,
   }));
   let original_data = data;
   let (before, parsed) = before_all(state, owners, id, name, data);
   let (result, data) = match &before {
      Before::Drop => {
         #[cfg(not(any(target_os = "android", target_os = "ios")))]
         record_rewrite(name, event, ObserverAction::Drop);
         HANDLING.set(None);
         return HandlerResult::ok(gateway.ok);
      },
      Before::Keep => (call(event), data),
      Before::Replace(json) => {
         #[cfg(not(any(target_os = "android", target_os = "ios")))]
         record_rewrite(name, event, ObserverAction::Replace(json.as_str().into()));
         let replaced = GatewayEvent {
            data: RawStr {
               ptr: json.as_ptr(),
               len: json.len(),
            },
            ..*event
         };
         (call(&replaced), json.as_str())
      },
   };
   if let (Before::Replace(json), "MESSAGE_CREATE" | "MESSAGE_UPDATE") = (&before, name) {
      remember_original(original_data, json);
   }
   after_all(state, owners, id, name, data, result.is(gateway.ok), parsed);
   HANDLING.set(None);
   result
}

#[derive(serde::Deserialize)]
struct Posted<'a> {
   #[serde(borrow)]
   content: Option<std::borrow::Cow<'a, str>>,
}

fn remember_original(before: &str, after: &str) {
   let (Ok(before), Ok(after)) = (
      serde_json::from_str::<Posted<'_>>(before),
      serde_json::from_str::<Posted<'_>>(after),
   ) else {
      return;
   };
   if let (Some(original), Some(shown)) = (before.content, after.content)
      && original != shown
      && !shown.trim().is_empty()
      && let Some(platform) = crate::platform()
   {
      platform.rewritten(original.into_owned(), shown.into_owned());
   }
}

unsafe fn text<'a>(raw: RawStr) -> Option<&'a str> {
   if raw.ptr.is_null() {
      return None;
   }
   str::from_utf8(unsafe { slice::from_raw_parts(raw.ptr, raw.len) }).ok()
}

fn run_js<T>(
   state: &State,
   work: impl FnOnce(&mut crate::js::Engine) -> Result<T, Error>,
) -> Option<T> {
   let outcome = guarded(|| {
      let mut engine = state
         .js
         .lock()
         .unwrap_or_else(std::sync::PoisonError::into_inner);
      work(&mut engine)
   })?;
   outcome.inspect_err(|err| log::error!("{err}")).ok()
}

fn guarded<T>(work: impl FnOnce() -> T) -> Option<T> {
   IN_JS.set(true);
   let outcome = panic::catch_unwind(AssertUnwindSafe(work));
   IN_JS.set(false);
   outcome
      .inspect_err(|_| log::error!("a gateway hook panicked, the event went through unmodified"))
      .ok()
}

#[cfg(test)]
mod account_tests {
   use std::time::Duration;

   use super::{
      meant_for,
      still_valid,
   };

   #[test]
   fn plugins_hear_only_the_account_on_screen() {
      let front = Some(11);
      assert!(meant_for(front, Some(11)));
      assert!(!meant_for(front, Some(22)));
      assert!(meant_for(front, None));
      assert!(meant_for(None, Some(22)));
   }

   #[test]
   fn a_known_store_owner_is_kept_longer_than_an_unknown_one() {
      assert!(still_valid(Some(11), Duration::from_secs(59)));
      assert!(!still_valid(Some(11), Duration::from_secs(60)));
      assert!(still_valid(None, Duration::from_secs(4)));
      assert!(!still_valid(None, Duration::from_secs(5)));
   }

   #[test]
   fn a_change_for_one_account_skips_the_others() {
      assert!(meant_for(Some(11), Some(11)));
      assert!(!meant_for(Some(11), Some(22)));
      assert!(meant_for(Some(11), None));
      assert!(meant_for(None, Some(22)));
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn waiting_changes_outlive_delivered_ones() {
      assert!(fresh(false, Duration::from_secs(600)));
      assert!(!fresh(false, Duration::from_secs(1801)));
      assert!(fresh(true, Duration::from_secs(59)));
      assert!(!fresh(true, Duration::from_secs(60)));
   }
}
