use std::{
   collections::HashSet,
   ffi::c_void,
   sync::{
      LazyLock,
      Mutex,
      OnceLock,
      PoisonError,
      RwLock,
      atomic::{
         AtomicBool,
         AtomicUsize,
         Ordering,
      },
      mpsc,
   },
   time::Instant,
};

use phoenix_hook::image::Image;
use phoenix_runtime::{
   Decoration,
   lists::{
      self,
      SideList,
   },
};
use phoenix_sigs::locate::{
   Frame,
   rows::{
      self,
      DmRow,
      MemberName,
      MemberRow,
      Recipient,
   },
};

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
use phoenix_hook::arm64 as member_hook;
#[cfg(x86_desktop)]
use phoenix_hook::x86 as member_hook;
#[cfg(any(x86_desktop, target_os = "macos"))]
use crate::redraw::{self, Target};
use crate::{
   accessories::{
      RenderedAccessory,
      Side,
      render_now,
   },
   cache::{
      BoundedCache,
      Drawn,
      batch,
   },
   gpui,
};

type NameChildFn = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> *mut c_void;

#[derive(PartialEq, Eq)]
enum CacheEntry {
   Pending,
   Partial(Vec<RenderedAccessory>),
   Ready(Vec<RenderedAccessory>),
}

const MAX_CACHE_ENTRIES: usize = 2048;
const RETRY_BUSY: std::time::Duration = std::time::Duration::from_millis(50);
const MOST_RETRIES: u8 = 120;
const QUICK_RETRIES: u8 = 20;
const RETRY_SLOW: std::time::Duration = std::time::Duration::from_millis(250);
const REDRAW_EVERY: std::time::Duration = std::time::Duration::from_millis(30);
pub const MIN_SNOWFLAKE: u64 = 1 << 40;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
   Members,
   Headers,
   Channels,
}

impl Place {
   pub fn redraw(self) {
      match self {
         Self::Members => {
            #[cfg(any(x86_desktop, target_os = "macos"))]
            if MEMBER_VIEW.load(Ordering::Relaxed) {
               redraw::invalidate_or_fallback(&[Target::Members, Target::Dms]);
            } else {
               redraw::invalidate(&[Target::Dms]);
               crate::accessories::invalidate_discord_windows();
            }
            #[cfg(x86_desktop)]
            redraw::kick();
            #[cfg(not(any(x86_desktop, target_os = "macos")))]
            crate::accessories::invalidate_discord_windows();
         },
         Self::Headers => crate::accessories::redraw(),
         Self::Channels => crate::channels::redraw_soon(),
      }
   }

   const fn wasm(self) -> &'static [(Decoration, Side)] {
      match self {
         Self::Members => &[(Decoration::MemberName, Side::Start)],
         Self::Headers => {
            &[(Decoration::AuthorName, Side::Start), (Decoration::AuthorRole, Side::End)]
         },
         Self::Channels => {
            &[(Decoration::ChannelStart, Side::Start), (Decoration::ChannelEnd, Side::End)]
         },
      }
   }

   pub const fn of(decoration: Decoration) -> Option<Self> {
      match decoration {
         Decoration::MemberName => Some(Self::Members),
         Decoration::AuthorName | Decoration::AuthorRole => Some(Self::Headers),
         Decoration::ChannelStart | Decoration::ChannelEnd => Some(Self::Channels),
         Decoration::MessageContent
         | Decoration::MessageContentMarkup
         | Decoration::MessageContentAbove
         | Decoration::MessageHeader
         | Decoration::MessageText
         | Decoration::ServerTooltip
         | Decoration::MentionName
         | Decoration::ReactionFaces
         | Decoration::ProfileSection => None,
      }
   }

   pub const fn decorations(self) -> &'static Decorations {
      match self {
         Self::Members => &MEMBERS,
         Self::Headers => &HEADERS,
         Self::Channels => &CHANNELS,
      }
   }
}

pub struct Decorations {
   place:  Place,
   active: AtomicUsize,
   cache:  LazyLock<RwLock<BoundedCache<CacheEntry>>>,
   stale:  LazyLock<RwLock<BoundedCache<Vec<RenderedAccessory>>>>,
   worker: OnceLock<mpsc::Sender<u64>>,
   slow:   AtomicBool,
   drawn:  LazyLock<Mutex<Drawn>>,
   redraw: AtomicBool,
}

static MEMBER_VIEW: AtomicBool = AtomicBool::new(false);

pub static MEMBERS: Decorations = Decorations::new(Place::Members);
pub static HEADERS: Decorations = Decorations::new(Place::Headers);
pub static CHANNELS: Decorations = Decorations::new(Place::Channels);

fn in_order(items: impl Iterator<Item = RenderedAccessory>) -> Vec<RenderedAccessory> {
   let mut items = items.collect::<Vec<_>>();
   items.sort_by_key(|item| item.priority);
   items
}

impl Decorations {
   const fn new(place: Place) -> Self {
      Self {
         place,
         active: AtomicUsize::new(0),
         cache: LazyLock::new(|| RwLock::new(BoundedCache::new(MAX_CACHE_ENTRIES))),
         stale: LazyLock::new(|| RwLock::new(BoundedCache::new(MAX_CACHE_ENTRIES))),
         worker: OnceLock::new(),
         slow: AtomicBool::new(false),
         drawn: LazyLock::new(Mutex::default),
         redraw: AtomicBool::new(false),
      }
   }

   pub fn active(&self) -> bool {
      self.active.load(Ordering::Relaxed) > 0 || self.wasm_active()
   }

   fn wasm_active(&self) -> bool {
      self
         .place
         .wasm()
         .iter()
         .any(|&(decoration, _)| phoenix_runtime::wasm_decorates(decoration))
   }

   pub fn redecorate(&'static self, id: Option<u64>) {
      let active = self.active();
      if active && id.is_some_and(|id| self.cache.read().is_ok_and(|map| !map.contains_key(id))) {
         return;
      }
      let one_waits = active && id.is_some();
      #[cfg(x86_desktop)]
      if self.place == Place::Members && !one_waits {
         rows_cache::mark(id);
      }
      let mut queued = Vec::new();
      let on_screen = (active && id.is_none()).then(|| self.on_screen());
      if let Ok(mut map) = self.cache.write() {
         let users = match id {
            Some(id) => vec![id],
            None => map.keys(),
         };
         for user in users {
            if let Some(CacheEntry::Ready(items) | CacheEntry::Partial(items)) = map.get(user)
               && !items.is_empty()
               && let Ok(mut stale) = self.stale.write()
            {
               stale.insert(user, items.clone());
            }
            if on_screen.as_ref().is_some_and(|shown| !shown.contains(&user)) {
               continue;
            }
            if active {
               map.insert(user, CacheEntry::Pending);
               queued.push(user);
            } else {
               let _ = map.remove(user);
            }
         }
         if let Some(shown) = &on_screen {
            map.keep(shown);
         }
      }
      let answers_first = on_screen.is_some() && !queued.is_empty();
      if answers_first {
         self.redraw.store(true, Ordering::Release);
      }
      if !queued.is_empty() {
         let worker = self.ensure_worker();
         for user in queued {
            let _ = worker.send(user);
         }
      }
      if !one_waits && !answers_first {
         self.place.redraw();
      }
   }

   fn on_screen(&self) -> HashSet<u64> {
      #[allow(unused_mut)]
      let mut shown = self.drawn.lock().unwrap_or_else(PoisonError::into_inner).lately(Instant::now());
      #[cfg(x86_desktop)]
      match self.place {
         Place::Members => shown.extend(rows_cache::shown(rows_cache::List::Members)),
         Place::Channels => shown.extend(rows_cache::shown(rows_cache::List::Channels)),
         _ => {},
      }
      shown
   }

   pub fn set_active_count(&'static self, count: usize) {
      self.active.store(count, Ordering::Release);
      if count > 0 {
         self.ensure_worker();
      }
   }

   fn is_ready(&self, user_id: u64) -> bool {
      self.cache.read().is_ok_and(|map| matches!(map.get(user_id), Some(CacheEntry::Ready(_))))
   }

   fn stale_items(&self, user_id: u64) -> Option<Vec<RenderedAccessory>> {
      self.stale.read().ok()?.get(user_id).filter(|items| !items.is_empty()).cloned()
   }

   pub fn clear_cache(&self) {
      self.slow.store(false, Ordering::Relaxed);
      if let Ok(mut map) = self.cache.write() {
         map.clear();
      }
   }

   pub fn set_rendered(&'static self, user_id: u64, items: Vec<RenderedAccessory>) {
      if self.store_js(user_id, items) {
         #[cfg(x86_desktop)]
         if self.place == Place::Members {
            rows_cache::mark(Some(user_id));
         }
         self.place.redraw();
      }
   }

   fn store_js(&'static self, user_id: u64, mut items: Vec<RenderedAccessory>) -> bool {
      items.sort_by_key(|a| a.priority);
      let wasm_after = self.wasm_active();
      let entry = if wasm_after {
         CacheEntry::Partial(items)
      } else {
         CacheEntry::Ready(items)
      };
      let changed = self.cache.write().is_ok_and(|mut map| {
         let same = map.get(user_id) == Some(&entry);
         map.insert(user_id, entry);
         !same
      });
      if wasm_after {
         let _ = self.ensure_worker().send(user_id);
      }
      changed
   }

   fn ensure_worker(&'static self) -> &'static mpsc::Sender<u64> {
      self.worker.get_or_init(|| {
         let (tx, rx) = mpsc::channel::<u64>();
         let name = match self.place {
            Place::Members => "velacord-members",
            Place::Headers => "velacord-headers",
            Place::Channels => "velacord-channels",
         };
         let _ = std::thread::Builder::new()
            .name(name.to_owned())
            .spawn(move || {
               let mut tries = std::collections::HashMap::<u64, u8>::new();
               while let Ok(id) = rx.recv() {
                  let mut retry = Vec::new();
                  let mut uids = batch(id, &rx);
                  let mut any_drawn = self.redraw.swap(false, Ordering::AcqRel);
                  #[cfg(x86_desktop)]
                  if self.place == Place::Members && uids.len() > 1 {
                     let shown = rows_cache::shown(rows_cache::List::Members);
                     uids.sort_by_key(|uid| !shown.contains(uid));
                  }
                  let mut last_redraw = Instant::now();
                  let mut longest = 0u8;
                  for uid in uids {
                     if any_drawn && last_redraw.elapsed() >= REDRAW_EVERY {
                        self.place.redraw();
                        any_drawn = false;
                        last_redraw = Instant::now();
                     }
                     if !self.active() {
                        break;
                     }
                     let Some((revision, partial)) = self.cache.read().ok().and_then(|map| {
                        let partial = match map.get(uid)? {
                           CacheEntry::Pending => false,
                           CacheEntry::Partial(_) => true,
                           CacheEntry::Ready(_) => return None,
                        };
                        Some((map.revision(uid)?, partial))
                     }) else {
                        continue;
                     };
                     let mut items = if partial {
                        Vec::new()
                     } else {
                        phoenix_runtime::engine().map_or_default(|engine| {
                           crate::js::ui::render_decorations(&engine, self.place, uid)
                        })
                     };
                     let mut missed = false;
                     for &(decoration, side) in self.place.wasm() {
                        let (rendered, busy) = phoenix_runtime::wasm_decorate_tried(decoration, uid);
                        missed |= busy;
                        items.extend(
                           rendered
                              .into_iter()
                              .map(|rendered| RenderedAccessory::from_wasm(&rendered, side)),
                        );
                     }
                     if missed {
                        let tried = tries.entry(uid).or_insert(0);
                        *tried += 1;
                        if *tried <= MOST_RETRIES {
                           let js = self.cache.read().ok().and_then(|map| match map.get(uid) {
                              Some(CacheEntry::Partial(js)) => Some(js.clone()),
                              _ => None,
                           });
                           let mut shown = js.unwrap_or_default().into_iter().chain(items.iter().cloned()).collect::<Vec<_>>();
                           shown.sort_by_key(|a| a.priority);
                           let before = self.stale_items(uid).unwrap_or_default();
                           if shown != before {
                              if let Ok(mut stale) = self.stale.write() {
                                 stale.insert(uid, shown);
                              }
                              any_drawn = true;
                              #[cfg(x86_desktop)]
                              if self.place == Place::Members {
                                 rows_cache::mark(Some(uid));
                              }
                           }
                           longest = longest.max(*tried);
                           retry.push(uid);
                           continue;
                        }
                     }
                     tries.remove(&uid);
                     let stale = self.stale_items(uid).unwrap_or_default();
                     let changed = self.cache.write().is_ok_and(|mut map| {
                        let partial = match map.get(uid) {
                           Some(CacheEntry::Partial(js)) => js.clone(),
                           _ => Vec::new(),
                        };
                        let shown = if partial.is_empty() { stale } else { partial.clone() };
                        let items = in_order(partial.into_iter().chain(items));
                        let changed = items != shown;
                        map.replace_at(uid, revision, CacheEntry::Ready(items)).is_some() && changed
                     });
                     if self.is_ready(uid)
                        && let Ok(mut stale) = self.stale.write()
                     {
                        stale.remove(uid);
                     }
                     if changed {
                        any_drawn = true;
                        #[cfg(x86_desktop)]
                        if self.place == Place::Members {
                           rows_cache::mark(Some(uid));
                        }
                     }
                  }
                  if any_drawn {
                     self.place.redraw();
                  }
                  if !retry.is_empty() {
                     let _ = std::thread::Builder::new().name(format!("{name}-retry")).spawn(move || {
                        std::thread::sleep(if longest <= QUICK_RETRIES { RETRY_BUSY } else { RETRY_SLOW });
                        if let Some(worker) = self.worker.get() {
                           for uid in retry {
                              let _ = worker.send(uid);
                           }
                        }
                     });
                  }
               }
            });
         tx
      })
   }

   pub fn lookup(&'static self, user_id: u64) -> Option<Vec<RenderedAccessory>> {
      self.drawn.lock().unwrap_or_else(PoisonError::into_inner).note(user_id, Instant::now());
      if let Ok(map) = self.cache.read()
         && let Some(entry) = map.get(user_id)
      {
         return match entry {
            CacheEntry::Ready(items) if !items.is_empty() => Some(items.clone()),
            CacheEntry::Ready(_) => None,
            CacheEntry::Partial(items) if !items.is_empty() => Some(items.clone()),
            _ => self.stale_items(user_id),
         };
      }
      let queue = self.cache.write().is_ok_and(|mut map| {
         if map.contains_key(user_id) {
            return false;
         }
         map.insert(user_id, CacheEntry::Pending);
         true
      });
      if !queue {
         return self.stale_items(user_id);
      }
      let Some(mut items) = render_now(&self.slow, |engine| {
         crate::js::ui::render_decorations(engine, self.place, user_id)
      }) else {
         let _ = self.ensure_worker().send(user_id);
         return self.stale_items(user_id);
      };
      items.sort_by_key(|a| a.priority);
      self.store_js(user_id, items.clone());
      if items.is_empty() { self.stale_items(user_id) } else { Some(items) }
   }
}

static ORIG_NAME_CHILD: OnceLock<NameChildFn> = OnceLock::new();
static CLOSURE_SLOT: AtomicUsize = AtomicUsize::new(ENV_IS_FRAME);
const ENV_IS_FRAME: usize = usize::MAX;
static ENV_USER_ID: AtomicUsize = AtomicUsize::new(0);

pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   #[cfg(x86_desktop)]
   rows_cache::install(image, ix);
   let member = crate::located::get("rows::member_row", || rows::member_row(ix));
   #[cfg(arm64_desktop)]
   if let Ok(MemberRow {
      func,
      name: MemberName::Builder {
         stack_args, adds, ..
      },
      ..
   }) = &member
   {
      arm64::install_builder(image, *func, *stack_args, adds);
   }
   #[cfg(x86_desktop)]
   if let Ok(MemberRow {
      func,
      name: MemberName::Builder {
         sites,
         stack_args,
         adds,
      },
      ..
   }) = &member
   {
      install_builder(image, *func, sites, *stack_args, adds);
   }
   if !gpui::supports_accessories() {
      log::warn!("desktop members: GPUI text/push primitives unavailable, skipping");
      return;
   }
   gpui::locate_svg(ix);
   let dm = crate::located::DM_ROW.get(ix);
   #[cfg(any(x86_desktop, target_os = "macos"))]
   if redraw::available()
      && let Ok(row) = &member
   {
      for (view, hook) in row.views.iter().zip(&MEMBER_HOOKS) {
         install_member_capture(image, hook, view.func, view.window);
      }
   }
   #[cfg(x86_desktop)]
   if let Ok(MemberRow {
      func,
      name: MemberName::Calls { .. },
      ..
   }) = &member
   {
      match crate::located::get("rows::node_row", || rows::node_row(ix, *func)) {
         Ok(row) => install_node_row(image, row),
         Err(err) => log::warn!("desktop members: {err}, skipping plain rows"),
      }
   }
   match member {
      Ok(MemberRow {
         name:
            MemberName::Calls {
               sites,
               frame,
               closure_slot,
               env,
            },
         ..
      }) => install_name(image, &sites, frame, closure_slot, env),
      #[cfg(arm64_desktop)]
      Ok(MemberRow {
         name: MemberName::Closure { closure, env },
         ..
      }) => arm64::install_member(image, closure, env),
      Ok(MemberRow {
         name: MemberName::Builder { .. },
         ..
      }) => {},
      #[cfg(not(arm64_desktop))]
      Ok(_) => log::warn!("desktop members: the member row hooks no name calls, skipping"),
      Err(err) => log::warn!("desktop members: {err}, skipping"),
   }
   match dm {
      Ok(DmRow {
         site,
         some,
         user,
         recipient: Recipient::Frame(frame),
         window,
         ..
      }) => install_dm(image, site, frame, some, user, window),
      #[cfg(arm64_desktop)]
      Ok(
         row @ DmRow {
            recipient: Recipient::Props { child },
            ..
         },
      ) => arm64::install_dm(image, &row, child),
      #[cfg(not(arm64_desktop))]
      Ok(_) => log::warn!("desktop members: the DM row hooks no name call, skipping the DM list"),
      Err(err) => log::warn!("desktop members: {err}, skipping the DM list"),
   }
}

#[cfg(any(x86_desktop, target_os = "macos"))]
static MEMBER_HOOKS: [OnceLock<phoenix_hook::Observed>; 2] = [OnceLock::new(), OnceLock::new()];

#[cfg(any(x86_desktop, target_os = "macos"))]
fn install_member_capture(
   image: &Image<'static>,
   slot: &OnceLock<phoenix_hook::Observed>,
   func: usize,
   window: usize,
) {
   match unsafe { member_hook::observe(image, func, capture_member, window) } {
      Ok(hook) => {
         let _ = slot.set(hook);
         MEMBER_VIEW.store(true, Ordering::Relaxed);
         redraw::watch(Target::Members);
      },
      Err(err) => log::warn!("desktop members: member view capture failed: {err}"),
   }
}

#[cfg(any(x86_desktop, target_os = "macos"))]
extern "C" fn capture_member(slot: usize, regs: &member_hook::Regs) {
   #[cfg(x86_desktop)]
   let window = {
      #[cfg(windows)]
      let (args, first_stack) = (regs.args(), 0x28);
      #[cfg(not(windows))]
      let (args, first_stack) = ([regs.rdi, regs.rsi, regs.rdx, regs.rcx, regs.r8, regs.r9], 8);
      args.get(slot).copied().unwrap_or_else(|| {
         let offset = first_stack + (slot - args.len()) * size_of::<u64>();
         let entry = std::ptr::from_ref(regs)
            .cast::<u8>()
            .wrapping_add(std::mem::offset_of!(member_hook::Regs, ret));
         unsafe { entry.wrapping_add(offset).cast::<u64>().read_unaligned() }
      })
   };
   #[cfg(target_arch = "aarch64")]
   let Some(window) = regs.x.get(slot).copied() else { return };
   let Ok(window) = usize::try_from(window) else { return };
   unsafe {
      redraw::capture(Target::Members, std::ptr::with_exposed_provenance_mut(window));
   }
}

fn callee_at(image: &Image<'_>, site: usize) -> Option<usize> {
   let code = image.read(site, 6).or_else(|| image.read(site, 5))?;
   phoenix_hook::x86::call_target(image, code, site).map(|(_, callee)| callee)
}

static ORIG_DM_CHILD: OnceLock<NameChildFn> = OnceLock::new();
static DM_SOME: AtomicUsize = AtomicUsize::new(0);
static DM_USER: AtomicUsize = AtomicUsize::new(0);
#[cfg(x86_desktop)]
static DM_WINDOW: OnceLock<usize> = OnceLock::new();

fn install_dm(
   image: &Image<'static>,
   site: usize,
   frame: Frame,
   some: usize,
   user: usize,
   window: Option<usize>,
) {
   let Some(target) = callee_at(image, site) else {
      return;
   };
   DM_SOME.store(some, Ordering::Release);
   DM_USER.store(user, Ordering::Release);
   #[cfg(x86_desktop)]
   if let Some(window) = window {
      let _ = DM_WINDOW.set(window);
      redraw::watch(Target::Dms);
   }
   #[cfg(not(x86_desktop))]
   let _ = window;
   let _ = ORIG_DM_CHILD.set(unsafe { std::mem::transmute::<usize, NameChildFn>(target) });
   let island = frame.island(phoenix_hook::x86::Abi::of(image).arg(3));
   match unsafe { image.hook_call(site, &island, dm_child_detour as *const () as usize) } {
      Ok(_) => log::info!("desktop members: hooked the DM name @ {site:#x}"),
      Err(err) => log::warn!("desktop members: DM name hook failed: {err}"),
   }
}

unsafe extern "C" fn dm_child_detour(
   out: *mut c_void,
   div: *mut c_void,
   child: *mut c_void,
   frame: *const u8,
) -> *mut c_void {
   let Some(orig) = ORIG_DM_CHILD.get().copied() else {
      return out;
   };
   let row = unsafe { orig(out, div, child) };
   #[cfg(x86_desktop)]
   if let Some(&slot) = DM_WINDOW.get()
      && !frame.is_null()
   {
      unsafe {
         let window = frame.add(slot).cast::<*mut c_void>().read_unaligned();
         redraw::capture(Target::Dms, window);
      }
   }
   if !people_active(SideList::DirectMessages) || row.is_null() || frame.is_null() {
      return row;
   }
   let user_id = unsafe {
      let slot = |at: &AtomicUsize| {
         frame
            .add(at.load(Ordering::Relaxed))
            .cast::<u64>()
            .read_unaligned()
      };
      if slot(&DM_SOME) == 0 {
         return row;
      }
      slot(&DM_USER)
   };
   decorate(row, user_id, DM_LEAD, SideList::DirectMessages);
   row
}

const ICON_SIZE: f32 = gpui::icon_px(gpui::NAME_PIECE_PX);

const DM_LEAD: f32 = 4.0;

fn install_name(
   image: &Image<'static>,
   sites: &[usize],
   frame: Frame,
   closure_slot: Option<usize>,
   env: usize,
) {
   CLOSURE_SLOT.store(closure_slot.unwrap_or(ENV_IS_FRAME), Ordering::Release);
   ENV_USER_ID.store(env, Ordering::Release);
   let island = frame.island(phoenix_hook::x86::Abi::of(image).arg(3));
   for &site in sites {
      let Some(target) = callee_at(image, site) else {
         continue;
      };
      let _ = ORIG_NAME_CHILD.set(unsafe { std::mem::transmute::<usize, NameChildFn>(target) });
      match unsafe { image.hook_call(site, &island, name_child_detour as *const () as usize) } {
         Ok(_) => log::info!("desktop members: hooked the member name @ {site:#x}"),
         Err(err) => log::warn!("desktop members: member name hook failed: {err}"),
      }
   }
}

#[cfg(x86_desktop)]
type BuilderFn =
   unsafe extern "C" fn(u64, usize, usize, usize, usize, usize, usize, usize) -> *mut c_void;

#[cfg(x86_desktop)]
static ORIG_BUILDER: OnceLock<BuilderFn> = OnceLock::new();
#[cfg(x86_desktop)]
type AddNameFn = unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void;
#[cfg(x86_desktop)]
const ADDS: usize = 4;
#[cfg(x86_desktop)]
static ORIG_ADDS: [OnceLock<AddNameFn>; ADDS] = [const { OnceLock::new() }; ADDS];

#[cfg(x86_desktop)]
std::thread_local! {
   static BUILT_FOR: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[cfg(x86_desktop)]
fn install_builder(
   image: &Image<'static>,
   builder: usize,
   sites: &[usize],
   stack_args: usize,
   adds: &[usize],
) {
   let registers = phoenix_hook::x86::Abi::of(image).arg_regs().len();
   if registers + stack_args > 8 {
      log::warn!(
         "desktop members: the member name builder reads {stack_args} stack arguments, skipping"
      );
      return;
   }
   if adds.len() > ADDS {
      log::warn!("desktop members: {} member name adds, skipping", adds.len());
      return;
   }
   let _ = ORIG_BUILDER.set(unsafe { std::mem::transmute::<usize, BuilderFn>(builder) });
   for &site in sites {
      match unsafe { image.hook_call(site, &[], builder_detour as *const () as usize) } {
         Ok(target) if target == builder => {
            log::info!("desktop members: hooked the member name builder @ {site:#x}");
         },
         Ok(target) => log::warn!("desktop members: {site:#x} called {target:#x}"),
         Err(err) => log::warn!("desktop members: member name builder hook failed: {err}"),
      }
   }
   let detours: [usize; ADDS] = [
      add_name_detour::<0> as *const () as usize,
      add_name_detour::<1> as *const () as usize,
      add_name_detour::<2> as *const () as usize,
      add_name_detour::<3> as *const () as usize,
   ];
   for ((&site, detour), orig) in adds.iter().zip(detours).zip(&ORIG_ADDS) {
      let Some(target) = callee_at(image, site) else {
         continue;
      };
      let _ = orig.set(unsafe { std::mem::transmute::<usize, AddNameFn>(target) });
      match unsafe { image.hook_call(site, &[], detour) } {
         Ok(_) => log::info!("desktop members: hooked the member name add @ {site:#x}"),
         Err(err) => log::warn!("desktop members: member name add hook failed: {err}"),
      }
   }
}

#[cfg(x86_desktop)]
static ORIG_NODE_ADD: OnceLock<AddNameFn> = OnceLock::new();
#[cfg(x86_desktop)]
static NODE_USER_ID: AtomicUsize = AtomicUsize::new(0);

#[cfg(x86_desktop)]
fn install_node_row(image: &Image<'static>, row: rows::NodeRow) {
   let Some(target) = callee_at(image, row.add) else {
      return;
   };
   NODE_USER_ID.store(row.id, Ordering::Release);
   let _ = ORIG_NODE_ADD.set(unsafe { std::mem::transmute::<usize, AddNameFn>(target) });
   let island = row.frame.island(phoenix_hook::x86::Abi::of(image).arg(2));
   match unsafe { image.hook_call(row.add, &island, node_add_detour as *const () as usize) } {
      Ok(_) => log::info!("desktop members: hooked the plain member name add @ {:#x}", row.add),
      Err(err) => log::warn!("desktop members: plain member name hook failed: {err}"),
   }
}

#[cfg(x86_desktop)]
unsafe extern "C" fn node_add_detour(
   row: *mut c_void,
   name: *mut c_void,
   frame: *const u8,
) -> *mut c_void {
   let Some(orig) = ORIG_NODE_ADD.get() else {
      return row;
   };
   let row = unsafe { orig(row, name) };
   if row.is_null() || frame.is_null() || !people_active(SideList::Members) {
      return row;
   }
   let user_id = unsafe {
      frame
         .add(NODE_USER_ID.load(Ordering::Relaxed))
         .cast::<u64>()
         .read_unaligned()
   };
   if user_id < MIN_SNOWFLAKE {
      return row;
   }
   match std::panic::catch_unwind(|| people_items(user_id, SideList::Members)) {
      Ok(Some(drawn)) => crate::headers::append_to_node(row, drawn, ICON_SIZE, user_id),
      _ => row,
   }
}

#[cfg(x86_desktop)]
unsafe extern "C" fn add_name_detour<const SITE: usize>(
   row: *mut c_void,
   parts: *mut c_void,
) -> *mut c_void {
   let Some(orig) = ORIG_ADDS[SITE].get() else {
      return row;
   };
   let row = unsafe { orig(row, parts) };
   let user_id = BUILT_FOR.replace(0);
   if user_id < MIN_SNOWFLAKE || row.is_null() || !people_active(SideList::Members) {
      return row;
   }
   match std::panic::catch_unwind(|| people_items(user_id, SideList::Members)) {
      Ok(Some(drawn)) => crate::headers::append_to_node(row, drawn, ICON_SIZE, user_id),
      _ => row,
   }
}

#[cfg(x86_desktop)]
unsafe extern "C" fn builder_detour(
   user_id: u64,
   a1: usize,
   a2: usize,
   a3: usize,
   a4: usize,
   a5: usize,
   a6: usize,
   a7: usize,
) -> *mut c_void {
   let Some(orig) = ORIG_BUILDER.get() else {
      return std::ptr::null_mut();
   };
   BUILT_FOR.set(user_id);
   rows_cache::adopt_current(user_id, rows_cache::List::Members);
   unsafe { orig(user_id, a1, a2, a3, a4, a5, a6, a7) }
}


unsafe extern "C" fn name_child_detour(
   out: *mut c_void,
   div: *mut c_void,
   child: *mut c_void,
   frame: *const u8,
) -> *mut c_void {
   let Some(orig) = ORIG_NAME_CHILD.get().copied() else {
      return out;
   };
   let row = unsafe { orig(out, div, child) };
   if !people_active(SideList::Members) || row.is_null() || frame.is_null() {
      return row;
   }
   let user_id = unsafe {
      let env = match CLOSURE_SLOT.load(Ordering::Relaxed) {
         ENV_IS_FRAME => frame,
         slot => frame.add(slot).cast::<*const u8>().read_unaligned(),
      };
      if env.is_null() {
         return row;
      }
      let id = env
         .add(ENV_USER_ID.load(Ordering::Relaxed))
         .cast::<*const u64>()
         .read_unaligned();
      if id.is_null() {
         return row;
      }
      id.read_unaligned()
   };
   decorate(row, user_id, 0.0, SideList::Members);
   row
}

pub fn dm_names_hooked() -> bool {
   #[cfg(arm64_desktop)]
   if arm64::dm_hooked() {
      return true;
   }
   ORIG_DM_CHILD.get().is_some()
}

pub fn member_names_hooked() -> bool {
   #[cfg(arm64_desktop)]
   if arm64::member_hooked() {
      return true;
   }
   #[cfg(x86_desktop)]
   if ORIG_ADDS.iter().any(|add| add.get().is_some()) || ORIG_NODE_ADD.get().is_some() {
      return true;
   }
   ORIG_NAME_CHILD.get().is_some()
}

fn people_active(list: SideList) -> bool {
   MEMBERS.active() || lists::marking(list)
}

fn people_items(user_id: u64, list: SideList) -> Option<Vec<RenderedAccessory>> {
   let mut items = if MEMBERS.active() {
      MEMBERS.lookup(user_id).unwrap_or_default()
   } else {
      Vec::new()
   };
   if let Some(marks) = lists::marks(list, user_id) {
      items.extend(marks.iter().map(crate::accessories::mark_item));
   }
   fit(&mut items);
   (!items.is_empty()).then_some(items)
}

const LIST_ROOM: f32 = 120.0;
const LIST_ICON: f32 = 20.0;
const LIST_GAP: f32 = 14.0;
const LETTER: f32 = 8.0;
const CAPITAL: f32 = 10.0;
const SHORT_TAG: usize = 3;
const LEAST_LETTERS: usize = 3;

fn letter(c: char) -> f32 {
   if c.is_uppercase() { CAPITAL } else { LETTER }
}

fn text_room(text: &str) -> f32 {
   LIST_GAP + text.chars().map(letter).sum::<f32>()
}

fn fit(items: &mut Vec<RenderedAccessory>) {
   fn short(text: &str) -> bool {
      !text.chars().any(char::is_lowercase) || text.chars().count() <= SHORT_TAG
   }
   fn cut(text: &mut String, room: &mut f32) {
      if text.is_empty() || short(text) {
         return;
      }
      let full = text_room(text);
      if full <= *room {
         *room -= full;
         return;
      }
      let mut used = LIST_GAP + LETTER;
      let kept = text
         .chars()
         .take_while(|c| {
            used += letter(*c);
            used <= *room
         })
         .collect::<String>();
      if kept.chars().count() < LEAST_LETTERS {
         text.clear();
      } else {
         *text = format!("{}\u{2026}", kept.trim_end());
         *room = 0.0;
      }
   }
   let fixed = |text: &str, icons: usize| {
      let tag = if text.is_empty() || !short(text) { 0.0 } else { text_room(text) };
      tag + LIST_ICON * icons as f32
   };
   let mut room = LIST_ROOM
      - items
         .iter()
         .map(|item| {
            if item.pieces.is_empty() {
               fixed(&item.text, item.icons.len())
            } else {
               item.pieces.iter().map(|piece| fixed(&piece.text, piece.icons.len())).sum()
            }
         })
         .sum::<f32>();
   for item in items.iter_mut() {
      if item.pieces.is_empty() {
         cut(&mut item.text, &mut room);
      } else {
         for piece in &mut item.pieces {
            cut(&mut piece.text, &mut room);
         }
         item.pieces.retain(|piece| !piece.text.is_empty() || !piece.icons.is_empty());
      }
   }
   items.retain(|item| !item.text.is_empty() || !item.icons.is_empty() || !item.pieces.is_empty());
}

fn decorate(row: *mut c_void, user_id: u64, lead: f32, list: SideList) {
   if user_id < MIN_SNOWFLAKE {
      return;
   }
   if let Some(lines) = lines_for(user_id, list) {
      let _ = std::panic::catch_unwind(|| gpui::append_pieces(row, &lines, lead));
   }
}

fn lines_for(user_id: u64, list: SideList) -> Option<Vec<gpui::Piece>> {
   let lines = people_items(user_id, list)?
      .iter()
      .filter(|item| !item.text.is_empty() || !item.icons.is_empty())
      .map(RenderedAccessory::piece)
      .collect::<Vec<_>>();
   (!lines.is_empty()).then_some(lines)
}

#[cfg(arm64_desktop)]
mod arm64 {
   use std::cell::Cell;

   use super::{
      AtomicUsize,
      DM_LEAD,
      DmRow,
      Image,
      MIN_SNOWFLAKE,
      NameChildFn,
      OnceLock,
      Ordering,
      SideList,
      c_void,
      decorate,
      people_active,
      people_items,
   };

   type DmRowFn = unsafe extern "C" fn(
      *mut c_void,
      *mut c_void,
      *const u8,
      *mut c_void,
      *mut c_void,
   ) -> *mut c_void;

   static ORIG_MEMBER_NAME: OnceLock<NameChildFn> = OnceLock::new();
   static MEMBER_ENV_USER_ID: AtomicUsize = AtomicUsize::new(0);

   static ORIG_DM_ROW: OnceLock<DmRowFn> = OnceLock::new();

   pub fn dm_hooked() -> bool {
      ORIG_DM_ROW.get().is_some()
   }

   pub fn member_hooked() -> bool {
      ORIG_MEMBER_NAME.get().is_some() || ORIG_ADDS.iter().any(|add| add.get().is_some())
   }
   static ORIG_DIV_CHILD_ANY: OnceLock<NameChildFn> = OnceLock::new();
   static DM_NAME_RETURN: AtomicUsize = AtomicUsize::new(0);
   static DM_PROPS_SOME: AtomicUsize = AtomicUsize::new(0);
   static DM_PROPS_USER: AtomicUsize = AtomicUsize::new(0);

   thread_local! {
      static ACTIVE_DM_USER: Cell<u64> = const { Cell::new(0) };
      static BUILT_FOR: Cell<u64> = const { Cell::new(0) };
   }

   type BuilderFn = unsafe extern "C" fn(
      u64,
      usize,
      usize,
      usize,
      usize,
      usize,
      usize,
      usize,
      f64,
      f64,
      f64,
      f64,
      f64,
      f64,
      f64,
      f64,
   ) -> *mut c_void;
   type AddNameFn = unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void;
   const ADDS: usize = 4;

   static ORIG_BUILDER: OnceLock<BuilderFn> = OnceLock::new();
   static ORIG_ADDS: [OnceLock<AddNameFn>; ADDS] = [const { OnceLock::new() }; ADDS];

   pub fn install_builder(
      image: &Image<'static>,
      builder: usize,
      stack_args: usize,
      adds: &[usize],
   ) {
      if stack_args > 0 {
         log::warn!(
            "desktop members: the member name builder reads {stack_args} stack arguments, skipping"
         );
         return;
      }
      let mut targets = adds
         .iter()
         .filter_map(|&site| {
            let word = u32::from_le_bytes(image.read(site, 4)?.try_into().ok()?);
            match phoenix_hook::arm64::decode(word, site) {
               phoenix_hook::arm64::Insn::Bl { target } => Some(target),
               _ => None,
            }
         })
         .collect::<Vec<_>>();
      targets.sort_unstable();
      targets.dedup();
      if targets.is_empty() || targets.len() > ADDS {
         log::warn!(
            "desktop members: {} member name add targets, skipping",
            targets.len()
         );
         return;
      }
      let Some(orig) = (unsafe {
         crate::hook::<BuilderFn>(
            image,
            builder,
            builder_detour as *const () as usize,
            "desktop members: member name builder hook failed",
         )
      }) else {
         return;
      };
      let _ = ORIG_BUILDER.set(orig);
      log::info!("desktop members: hooked the member name builder @ {builder:#x}");
      let detours: [usize; ADDS] = [
         add_name_detour::<0> as *const () as usize,
         add_name_detour::<1> as *const () as usize,
         add_name_detour::<2> as *const () as usize,
         add_name_detour::<3> as *const () as usize,
      ];
      for ((target, detour), slot) in targets.into_iter().zip(detours).zip(&ORIG_ADDS) {
         if let Some(orig) = unsafe {
            crate::hook::<AddNameFn>(
               image,
               target,
               detour,
               "desktop members: member name add hook failed",
            )
         } {
            let _ = slot.set(orig);
            log::info!("desktop members: hooked the member name add @ {target:#x}");
         }
      }
   }

   #[allow(clippy::too_many_arguments)]
   unsafe extern "C" fn builder_detour(
      user_id: u64,
      a1: usize,
      a2: usize,
      a3: usize,
      a4: usize,
      a5: usize,
      a6: usize,
      a7: usize,
      f0: f64,
      f1: f64,
      f2: f64,
      f3: f64,
      f4: f64,
      f5: f64,
      f6: f64,
      f7: f64,
   ) -> *mut c_void {
      let Some(orig) = ORIG_BUILDER.get() else {
         return std::ptr::null_mut();
      };
      BUILT_FOR.set(user_id);
      unsafe {
         orig(
            user_id, a1, a2, a3, a4, a5, a6, a7, f0, f1, f2, f3, f4, f5, f6, f7,
         )
      }
   }

   unsafe extern "C" fn add_name_detour<const SITE: usize>(
      row: *mut c_void,
      parts: *mut c_void,
   ) -> *mut c_void {
      let Some(orig) = ORIG_ADDS[SITE].get() else {
         return row;
      };
      let row = unsafe { orig(row, parts) };
      let user_id = BUILT_FOR.replace(0);
      if user_id < MIN_SNOWFLAKE || row.is_null() || !people_active(SideList::Members) {
         return row;
      }
      match std::panic::catch_unwind(|| people_items(user_id, SideList::Members)) {
         Ok(Some(drawn)) => crate::headers::arm64::append_to_node(row, drawn, super::ICON_SIZE),
         _ => row,
      }
   }

   pub fn install_member(image: &Image<'static>, closure: usize, env_user_id: usize) {
      MEMBER_ENV_USER_ID.store(env_user_id, Ordering::Release);
      if let Some(orig) = unsafe {
         crate::hook_sret::<NameChildFn>(
            image,
            closure,
            member_name_detour as *const () as usize,
            "desktop members: member name hook failed",
         )
      } {
         let _ = ORIG_MEMBER_NAME.set(orig);
         log::info!(
            "desktop members: hooked member name closure @ {closure:#x} (env +{env_user_id:#x})"
         );
      }
   }

   pub fn install_dm(image: &Image<'static>, row: &DmRow, child: usize) {
      DM_PROPS_SOME.store(row.some, Ordering::Release);
      DM_PROPS_USER.store(row.user, Ordering::Release);
      DM_NAME_RETURN.store(row.site + 4, Ordering::Release);
      let hooked = unsafe {
         let Some(orig_row) = crate::hook_sret::<DmRowFn>(
            image,
            row.func,
            dm_row_detour as *const () as usize,
            "desktop members: DM row hook failed",
         ) else {
            return;
         };
         let _ = ORIG_DM_ROW.set(orig_row);
         match image.hook_sret_entry(child, div_child_any_detour as *const () as usize, Some(3)) {
            Ok(orig) => {
               let _ = ORIG_DIV_CHILD_ANY.set(std::mem::transmute::<usize, NameChildFn>(orig));
               true
            },
            Err(err) => {
               log::warn!("desktop members: DM child hook failed: {err}");
               false
            },
         }
      };
      if hooked {
         log::info!(
            "desktop members: hooked DM row @ {:#x} (name @ {:#x}, child {child:#x})",
            row.func,
            row.site
         );
      }
   }

   unsafe extern "C" fn member_name_detour(
      out: *mut c_void,
      row: *mut c_void,
      env: *mut c_void,
   ) -> *mut c_void {
      let Some(orig) = ORIG_MEMBER_NAME.get().copied() else {
         return out;
      };
      let result = unsafe { orig(out, row, env) };
      if !people_active(SideList::Members) || result.is_null() || env.is_null() {
         return result;
      }
      let user_id = unsafe {
         let id_ptr = env
            .cast::<u8>()
            .add(MEMBER_ENV_USER_ID.load(Ordering::Relaxed))
            .cast::<*const u64>()
            .read_unaligned();
         if id_ptr.is_null() {
            return result;
         }
         id_ptr.read_unaligned()
      };
      decorate(result, user_id, 0.0, SideList::Members);
      result
   }

   unsafe extern "C" fn dm_row_detour(
      out: *mut c_void,
      a0: *mut c_void,
      props: *const u8,
      a2: *mut c_void,
      a3: *mut c_void,
   ) -> *mut c_void {
      let Some(orig) = ORIG_DM_ROW.get().copied() else {
         return out;
      };
      #[cfg(target_os = "macos")]
      if !a3.is_null() && crate::redraw::available() {
         unsafe {
            let app = a3.cast::<*mut c_void>().read();
            crate::redraw::observe_app(app);
            crate::redraw::capture(crate::redraw::Target::Dms, a2);
         }
      }
      let user_id = if people_active(SideList::DirectMessages) && !props.is_null() {
         unsafe {
            let some = props
               .add(DM_PROPS_SOME.load(Ordering::Relaxed))
               .cast::<u64>()
               .read_unaligned();
            if some != 0 {
               props
                  .add(DM_PROPS_USER.load(Ordering::Relaxed))
                  .cast::<u64>()
                  .read_unaligned()
            } else {
               0
            }
         }
      } else {
         0
      };
      let prev_user = ACTIVE_DM_USER.replace(user_id);
      let res = unsafe { orig(out, a0, props, a2, a3) };
      ACTIVE_DM_USER.set(prev_user);
      res
   }

   unsafe extern "C" fn div_child_any_detour(
      out: *mut c_void,
      div: *mut c_void,
      child: *mut c_void,
      ret: usize,
   ) -> *mut c_void {
      let Some(orig) = ORIG_DIV_CHILD_ANY.get().copied() else {
         return out;
      };
      let row = unsafe { orig(out, div, child) };
      let user_id = ACTIVE_DM_USER.get();
      if ret == DM_NAME_RETURN.load(Ordering::Relaxed) && user_id != 0 && !row.is_null() {
         decorate(row, user_id, DM_LEAD, SideList::DirectMessages);
      }
      row
   }
}

#[cfg(x86_desktop)]
pub mod rows_cache {
   use std::cell::Cell;
   use std::collections::HashSet;
   use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
   use std::sync::{Mutex, OnceLock, PoisonError};

   use phoenix_hook::image::Image;

   const ENTRY: usize = 168;
   const ENTRY_WIDTH: usize = 160;
   const STATE_FLAG: usize = 16;
   const STATE_SEARCHED: std::ops::Range<usize> = 0x400..0x900;
   const TABLE_WORDS: usize = 4;
   const LARGEST_TABLE: usize = 1 << 12;
   const MOST_SEARCHES: u32 = 4000;
   const MOST_HOLDERS: usize = 8;

   #[derive(Clone, Copy, Debug, PartialEq, Eq)]
   pub enum List {
      Members,
      Channels,
   }

   type RowFn = unsafe extern "C" fn(usize, *const usize, usize, usize) -> usize;
   static ORIG_ROW: OnceLock<RowFn> = OnceLock::new();

   thread_local! {
      static CURRENT: Cell<usize> = const { Cell::new(0) };
      static HOLDERS: std::cell::RefCell<Vec<(usize, List)>> = const { std::cell::RefCell::new(Vec::new()) };
   }

   #[derive(Default)]
   struct Dirty {
      all:    bool,
      groups: bool,
      users:  HashSet<u64>,
      lines:  bool,
   }

   static TABLE: AtomicUsize = AtomicUsize::new(0);
   static SEARCHES: AtomicU32 = AtomicU32::new(0);
   static DIRTY: Mutex<Option<Dirty>> = Mutex::new(None);
   static SHOWN: Mutex<std::collections::VecDeque<(u64, List)>> = Mutex::new(std::collections::VecDeque::new());
   const MOST_SHOWN: usize = 512;

   pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
      let found = crate::located::get("rows::list_row", || phoenix_sigs::locate::rows::list_row(ix));
      let target = match found {
         Ok(target) => target,
         Err(err) => {
            log::warn!("desktop members: list rows not found, member list updates on scroll only: {err}");
            return;
         },
      };
      if let Some(orig) = unsafe {
         crate::hook::<RowFn>(image, target, row_detour as *const () as usize, "desktop members: list row hook failed")
      } {
         let _ = ORIG_ROW.set(orig);
      }
   }

   unsafe extern "C" fn row_detour(a1: usize, holder: *const usize, a3: usize, a4: usize) -> usize {
      let Some(orig) = ORIG_ROW.get() else { return 0 };
      let state = if holder.is_null() { 0 } else { unsafe { holder.add(12).read() } };
      let prev = CURRENT.with(|c| c.replace(state));
      let out = unsafe { orig(a1, holder, a3, a4) };
      CURRENT.with(|c| c.set(prev));
      out
   }

   pub fn shown(wanted: List) -> HashSet<u64> {
      let shown = SHOWN.lock().unwrap_or_else(PoisonError::into_inner);
      shown.iter().filter(|&&(_, list)| list == wanted).map(|&(id, _)| id).collect()
   }

   pub fn words(bytes: &[u8]) -> Vec<usize> {
      bytes
         .chunks_exact(size_of::<usize>())
         .map(|word| usize::from_ne_bytes(word.try_into().expect("a chunk is one word")))
         .collect()
   }

   pub fn table_candidates(state: &[usize]) -> Vec<(usize, usize, usize)> {
      state
         .windows(TABLE_WORDS)
         .enumerate()
         .filter_map(|(at, window)| {
            let &[ctrl, mask, room, items] = window else { return None };
            let slots = mask.checked_add(1).filter(|slots| slots.is_power_of_two() && *slots <= LARGEST_TABLE)?;
            let filled = room.checked_add(items)?;
            (ctrl > 0xFFFF && ctrl % 16 == 0 && items > 0 && filled <= slots).then_some((at, ctrl, slots))
         })
         .collect()
   }

   pub fn holds_member(ctrl: &[u8], entries: &[u8], shown: &HashSet<u64>) -> bool {
      let slots = ctrl.len();
      (0..slots).filter(|&slot| ctrl[slot] & 0x80 == 0).any(|slot| {
         let Some(entry) = entries.get((slots - slot - 1) * ENTRY..).and_then(|rest| rest.get(..ENTRY)) else {
            return false;
         };
         let key = u64::from_ne_bytes(entry[..8].try_into().expect("a key is eight bytes"));
         let width = f32::from_ne_bytes(entry[ENTRY_WIDTH..ENTRY_WIDTH + 4].try_into().expect("a width is four bytes"));
         shown.contains(&key) && (16.0..8192.0).contains(&width)
      })
   }

   fn find_table(state: usize) -> Option<usize> {
      let from = state.checked_add(STATE_SEARCHED.start)?;
      let bytes = phoenix_hook::x86::read_memory(from, STATE_SEARCHED.len())?;
      let mut shown = shown(List::Members);
      shown.extend(self::shown(List::Channels));
      table_candidates(&words(&bytes)).into_iter().find_map(|(at, ctrl, slots)| {
         let tags = phoenix_hook::x86::read_memory(ctrl, slots).filter(|tags| tags.len() == slots)?;
         let size = slots * ENTRY;
         let entries = phoenix_hook::x86::read_memory(ctrl.checked_sub(size)?, size).filter(|all| all.len() == size)?;
         holds_member(&tags, &entries, &shown).then_some(STATE_SEARCHED.start + at * size_of::<usize>())
      })
   }

   fn table(state: usize) -> Option<usize> {
      match TABLE.load(Ordering::Relaxed) {
         0 => {
            let searches = SEARCHES.fetch_add(1, Ordering::Relaxed);
            if searches >= MOST_SEARCHES {
               SEARCHES.store(MOST_SEARCHES, Ordering::Relaxed);
               return None;
            }
            if searches + 1 == MOST_SEARCHES {
               log::warn!("desktop members: list row table not found, member list updates on scroll only");
            }
            let found = find_table(state)?;
            TABLE.store(found, Ordering::Relaxed);
            log::info!("desktop members: list row table at {found:#x} after {} rows", searches + 1);
            Some(found)
         },
         found => Some(found),
      }
   }

   pub fn adopt_current(id: u64, list: List) {
      let state = CURRENT.with(Cell::get);
      let table = (state != 0).then(|| table(state)).flatten();
      {
         let mut shown = SHOWN.lock().unwrap_or_else(PoisonError::into_inner);
         if !shown.contains(&(id, list)) {
            shown.push_back((id, list));
            if shown.len() > MOST_SHOWN {
               shown.pop_front();
            }
         }
      }
      if !table.is_some_and(|table| unsafe { plausible(state, table) }) {
         return;
      }
      HOLDERS.with(|holders| {
         let mut holders = holders.borrow_mut();
         if holders.contains(&(state, list)) {
            return;
         }
         unsafe {
            let weak = (state as *mut usize).add(1);
            weak.write(weak.read() + 1);
         }
         holders.push((state, list));
         let same = |&(_, held): &(usize, List)| held == list;
         if holders.iter().filter(|&held| same(held)).count() > MOST_HOLDERS
            && let Some(oldest) = holders.iter().position(same)
         {
            let (old, _) = holders.remove(oldest);
            unsafe {
               let weak = (old as *mut usize).add(1);
               let left = weak.read().saturating_sub(1);
               if left > 0 {
                  weak.write(left);
               }
            }
         }
      });
   }

   unsafe fn plausible(state: usize, table: usize) -> bool {
      const MOST: usize = 1 << 20;
      let read = |offset: usize| unsafe { (state as *const u8).add(offset).cast::<usize>().read() };
      let (strong, weak) = (read(0), read(8));
      let (ctrl, mask) = (read(table), read(table + 8));
      let (room, items) = (read(table + 16), read(table + 24));
      state % 8 == 0
         && (1..MOST).contains(&strong)
         && (1..MOST).contains(&weak)
         && ctrl != 0
         && mask < MOST
         && (mask + 1).is_power_of_two()
         && room <= mask + 1
         && items <= mask + 1
   }

   pub fn mark(user: Option<u64>) {
      let mut dirty = DIRTY.lock().unwrap_or_else(PoisonError::into_inner);
      let dirty = dirty.get_or_insert_with(Dirty::default);
      match user {
         Some(user) => {
            dirty.users.insert(user);
         },
         None => dirty.all = true,
      }
   }

   pub fn mark_channels() {
      DIRTY
         .lock()
         .unwrap_or_else(PoisonError::into_inner)
         .get_or_insert_with(Dirty::default)
         .lines = true;
   }

   pub fn mark_groups() {
      DIRTY
         .lock()
         .unwrap_or_else(PoisonError::into_inner)
         .get_or_insert_with(Dirty::default)
         .groups = true;
   }

   pub fn flush() -> Vec<(u32, u32)> {
      let mut rows = Vec::new();
      let Some(dirty) = DIRTY.lock().unwrap_or_else(PoisonError::into_inner).take() else {
         return rows;
      };
      let table = match TABLE.load(Ordering::Relaxed) {
         0 => return rows,
         table => table,
      };
      let members = if dirty.groups { shown(List::Members) } else { HashSet::new() };
      let others = dirty.all || dirty.groups || !dirty.users.is_empty();
      let mut busy = false;
      HOLDERS.with(|holders| {
         for &(state, list) in holders.borrow().iter() {
            if !(if list == List::Channels { dirty.lines } else { others }) {
               continue;
            }
            unsafe {
               let base = state as *const u8;
               if (state as *const usize).read() == 0 {
                  continue;
               }
               if !plausible(state, table) {
                  continue;
               }
               if base.add(STATE_FLAG).cast::<isize>().read() != 0 {
                  busy = true;
                  continue;
               }
               let ctrl = base.add(table).cast::<*mut u8>().read();
               let mask = base.add(table + 8).cast::<usize>().read();
               if ctrl.is_null() || mask >= 1 << 20 {
                  continue;
               }
               for slot in 0..=mask {
                  if ctrl.add(slot).read() & 0x80 != 0 {
                     continue;
                  }
                  let entry = ctrl.sub((slot + 1) * ENTRY);
                  let key = entry.cast::<u64>().read();
                  if list == List::Channels || dirty.all || dirty.users.contains(&key) || (dirty.groups && !members.contains(&key)) {
                     entry.add(ENTRY_WIDTH).cast::<f32>().write(f32::NAN);
                     rows.push((entry.add(88).cast::<u32>().read(), entry.add(92).cast::<u32>().read()));
                  }
               }
            }
         }
      });
      if busy {
         let mut slot = DIRTY.lock().unwrap_or_else(PoisonError::into_inner);
         let merged = slot.get_or_insert_with(Dirty::default);
         merged.all |= dirty.all;
         merged.groups |= dirty.groups;
         merged.users.extend(dirty.users);
         merged.lines |= dirty.lines;
         drop(slot);
         crate::redraw::retry_soon();
      }
      rows
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   fn text(text: &str) -> RenderedAccessory {
      RenderedAccessory {
         text: text.to_owned(),
         ..RenderedAccessory::default()
      }
   }

   fn fitted(texts: &[&str]) -> Vec<String> {
      let mut items = texts.iter().map(|item| text(item)).collect();
      fit(&mut items);
      items.into_iter().map(|item| item.text).collect()
   }

   #[cfg(x86_desktop)]
   #[test]
   fn a_row_table_is_only_taken_with_a_member_inside() {
      use rows_cache::{holds_member, table_candidates, words};
      const USER: u64 = 1_097_467_242_263_879_770;
      let state = [7, 0x20_0000, 3, 1, 2, 0x20_0008, 3, 1, 2, 0x20_0000, 4, 1, 2, 0x20_0000, 3, 3, 0].map(usize::to_ne_bytes);
      assert_eq!(table_candidates(&words(&state.concat())), [(1, 0x20_0000, 4)]);

      let ctrl = [0xFF, 0x12, 0x80, 0xFF];
      let mut entries = vec![0u8; 4 * 168];
      let at = 2 * 168;
      entries[at..at + 8].copy_from_slice(&USER.to_ne_bytes());
      entries[at + 160..at + 164].copy_from_slice(&264.0f32.to_ne_bytes());
      assert!(holds_member(&ctrl, &entries, &[USER].into()));
      assert!(!holds_member(&ctrl, &entries, &[USER + 1].into()));
      assert!(!holds_member(&[0xFF; 4], &entries, &[USER].into()));
      entries[at + 160..at + 164].copy_from_slice(&f32::NAN.to_ne_bytes());
      assert!(!holds_member(&ctrl, &entries, &[USER].into()));
   }

   #[test]
   fn list_names_keep_room_next_to_badges() {
      assert_eq!(fitted(&["xmitzux"]), ["xmitzux"]);
      assert_eq!(fitted(&["xmitzux", "OWNER"]), ["xmit\u{2026}", "OWNER"]);
      assert_eq!(fitted(&["a_rather_long_username"]), ["a_rather_lon\u{2026}"]);
      assert_eq!(fitted(&["long_name", "MOD"]), ["long_n\u{2026}", "MOD"]);
   }
}
