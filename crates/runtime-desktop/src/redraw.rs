use std::{
   collections::HashSet,
   ffi::c_void,
   mem::{
      self,
      Discriminant,
   },
   ptr,
   sync::{
      Mutex,
      MutexGuard,
      OnceLock,
      PoisonError,
      atomic::{
         AtomicBool,
         AtomicUsize,
         Ordering,
      },
   },
};

use phoenix_sigs::locate::gpui::{
   AppBorrow,
   EntitySlots,
   PostUpdateArg,
   ViewNotify,
};

const MAX_REGISTRATIONS: usize = 256;
const MAX_MEMBER_ROWS: usize = 128;
const MAX_VOICE_NAMES: usize = 64;
const MAX_CHANNEL_ROWS: usize = 96;
const MAX_PENDING: usize = 256;
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(C)]
pub struct EntityId {
   generation: u32,
   idx:        u32,
}

impl EntityId {
   pub const fn to_id(self) -> u64 {
      let [g0, g1, g2, g3] = self.generation.to_le_bytes();
      let [i0, i1, i2, i3] = self.idx.to_le_bytes();
      u64::from_le_bytes([g0, g1, g2, g3, i0, i1, i2, i3])
   }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Target {
   Composer { client: usize, channel: u64 },
   Messages,
   Members,
   MemberGroups,
   Dms,
   #[cfg(x86_desktop)]
   DmList,
   Channels,
   Panel,
   Voice,
   ServerRail,
   #[cfg(all(windows, x86_desktop))]
   WindowRow,
   ServerTooltip(u64),
   View(usize),
   Settings,
   Overlays,
}

impl Target {
   const fn only_repaints(self) -> bool {
      match self {
         Self::Composer { .. }
         | Self::Messages
         | Self::Members
         | Self::MemberGroups
         | Self::Dms
         | Self::Channels
         | Self::Voice
         | Self::ServerTooltip(_)
         | Self::Settings => true,
         #[cfg(x86_desktop)]
         Self::DmList => true,
         #[cfg(all(windows, x86_desktop))]
         Self::WindowRow => false,
         Self::Panel | Self::ServerRail | Self::View(_) | Self::Overlays => false,
      }
   }
}

#[derive(Default)]
struct Queue {
   registrations: Vec<(Target, EntityId)>,
   pending:       HashSet<EntityId>,
   wake_pending:  bool,
   watched:       HashSet<Discriminant<Target>>,
   lost:          HashSet<Discriminant<Target>>,
}

#[derive(Debug, PartialEq, Eq)]
enum Enqueue {
   Unavailable,
   NotShown,
   Coalesced,
   Post,
}

impl Queue {
   fn watch(&mut self, target: Target) {
      self.watched.insert(mem::discriminant(&target));
   }

   fn lose(&mut self, target: Target) {
      self.lost.insert(mem::discriminant(&target));
   }

   fn would_know(&self, target: Target) -> bool {
      let kind = mem::discriminant(&target);
      target.only_repaints() && self.watched.contains(&kind) && !self.lost.contains(&kind)
   }

   fn register(&mut self, key: Target, entity: EntityId) {
      self.watch(key);
      self.lost.remove(&mem::discriminant(&key));
      if let Some((current, _)) = self.registrations.iter_mut().find(|(target, id)| {
         *id == entity
            && (*target == key
               || matches!((*target, key), (Target::Composer { .. }, Target::Composer { .. })))
      }) {
         *current = key;
         return;
      }
      let most = match key {
         Target::Members => Some(MAX_MEMBER_ROWS),
         Target::Voice => Some(MAX_VOICE_NAMES),
         Target::Channels => Some(MAX_CHANNEL_ROWS),
         _ => None,
      };
      let same = |&(target, _): &(Target, EntityId)| target == key;
      let oldest = most.and_then(|_| self.registrations.iter().position(same));
      let full = most.is_some_and(|most| self.registrations.iter().filter(|&held| same(held)).count() >= most);
      if full || self.registrations.len() == MAX_REGISTRATIONS {
         let (gone, _) = self.registrations.remove(oldest.unwrap_or(0));
         if !full {
            self.lose(gone);
         }
      }
      self.registrations.push((key, entity));
   }

   fn enqueue(&mut self, targets: &[Target]) -> Enqueue {
      match self.enqueue_matching(|target| targets.contains(&target)) {
         Enqueue::NotShown if !targets.iter().all(|&target| self.would_know(target)) => Enqueue::Unavailable,
         enqueued => enqueued,
      }
   }

   fn invalidate_composers(&mut self) -> Enqueue {
      match self.enqueue_matching(|target| matches!(target, Target::Composer { .. })) {
         Enqueue::NotShown if !self.would_know(Target::Composer { client: 0, channel: 0 }) => Enqueue::Unavailable,
         enqueued => enqueued,
      }
   }

   fn enqueue_matching(&mut self, mut matches: impl FnMut(Target) -> bool) -> Enqueue {
      let entities = self
         .registrations
         .iter()
         .filter_map(|&(target, id)| matches(target).then_some(id))
         .collect::<HashSet<_>>();
      if entities.is_empty() {
         return Enqueue::NotShown;
      }
      if self.pending.len() + entities.difference(&self.pending).count() > MAX_PENDING {
         return Enqueue::Unavailable;
      }
      self.pending.extend(entities);
      if mem::replace(&mut self.wake_pending, true) {
         Enqueue::Coalesced
      } else {
         Enqueue::Post
      }
   }

   fn complete(&mut self) -> bool {
      self.wake_pending = !self.pending.is_empty();
      self.wake_pending
   }

   fn prune(&mut self, dead: &HashSet<EntityId>) {
      self.registrations.retain(|(_, id)| !dead.contains(id));
      self.pending.retain(|id| !dead.contains(id));
   }
}

fn remove_dead(
   batch: &mut HashSet<EntityId>,
   mut live: impl FnMut(EntityId) -> bool,
) -> HashSet<EntityId> {
   batch.extract_if(|&id| !live(id)).collect()
}

type Notify = unsafe extern "C" fn(*mut c_void, u32, u32);
type Update = unsafe extern "C" fn(*mut c_void);
type StrongDrop = unsafe extern "C" fn(*const *mut usize);

struct Layout {
   view:          ViewNotify,
   app:           AppBorrow,
   notify:        Notify,
   finish_update: Update,
   post_update:   Update,
   strong_drop:   StrongDrop,
}

static LAYOUT: OnceLock<Layout> = OnceLock::new();
static QUEUE: OnceLock<Mutex<Queue>> = OnceLock::new();
static APP: OnceLock<App> = OnceLock::new();
static WAKE: OnceLock<transport::Wake> = OnceLock::new();
static REACHED: AtomicBool = AtomicBool::new(false);

pub fn install(image: &phoenix_hook::image::Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   #[cfg(not(target_os = "linux"))]
   let _ = image;
   let found = crate::located::VIEW_NOTIFY
      .get(ix)
      .and_then(|view| crate::located::APP_BORROW.get(ix).map(|app| (view, app)));
   let (view, app) = match found {
      Ok(found) => found,
      Err(err) => {
         log::warn!("targeted GPUI redraw: {err}");
         return;
      },
   };
   let layout = unsafe {
      Layout {
         view,
         app,
         notify: mem::transmute::<usize, Notify>(view.notify),
         finish_update: mem::transmute::<usize, Update>(app.finish_update),
         post_update: mem::transmute::<usize, Update>(app.post_update),
         strong_drop: mem::transmute::<usize, StrongDrop>(app.strong_drop),
      }
   };
   let _ = LAYOUT.set(layout);
   #[cfg(target_os = "linux")]
   transport::install(image, ix);
}

pub fn available() -> bool {
   LAYOUT.get().is_some()
}

pub fn composer_window() -> Option<usize> {
   LAYOUT.get().map(|layout| layout.view.composer_window)
}

fn queue() -> MutexGuard<'static, Queue> {
   QUEUE
      .get_or_init(Mutex::default)
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
}

pub unsafe fn read_current_view(window: *mut c_void) -> Option<EntityId> {
   let view = &LAYOUT.get()?.view;
   if window.is_null() {
      return None;
   }
   let (ptr, len) = unsafe {
      (
         window
            .cast::<*const EntityId>()
            .byte_add(view.entity_stack_ptr)
            .read(),
         window
            .cast::<usize>()
            .byte_add(view.entity_stack_len)
            .read(),
      )
   };
   if ptr.is_null() || len > isize::MAX as usize / size_of::<EntityId>() {
      return None;
   }
   let last = len.checked_sub(1)?;
   Some(unsafe { ptr.add(last).read() })
}

struct App {
   cell:   usize,
   thread: std::thread::ThreadId,
}

pub unsafe fn observe_app(app: *mut c_void) {
   let Some(layout) = LAYOUT.get() else { return };
   if APP.get().is_some() || app.is_null() {
      return;
   }
   let fields = &layout.app;
   let cell = unsafe { app.cast::<*mut usize>().byte_add(fields.app_this).read() };
   if cell.is_null()
      || cell.addr() == usize::MAX
      || cell.wrapping_byte_add(fields.app_ptr).cast::<c_void>() != app
   {
      return;
   }
   let weak = unsafe {
      if cell.read() == 0 {
         return;
      }
      let weak = cell.add(1);
      let Some(count) = weak.read().checked_add(1) else {
         return;
      };
      weak.write(count);
      weak
   };
   if APP
      .set(App {
         cell:   cell.expose_provenance(),
         thread: std::thread::current().id(),
      })
      .is_err()
   {
      unsafe { weak.write(weak.read() - 1) };
   } else {
      #[cfg(not(target_os = "linux"))]
      if let Some(wake) = transport::Wake::new() {
         let _ = WAKE.set(wake);
      }
   }
}

pub fn app_on_this_thread() -> Option<*mut c_void> {
   let (layout, app) = (LAYOUT.get()?, APP.get()?);
   if app.thread != std::thread::current().id() {
      return None;
   }
   let cell = ptr::with_exposed_provenance_mut::<usize>(app.cell);
   unsafe {
      let strong = cell.read();
      if strong == 0 || strong == usize::MAX {
         return None;
      }
      Some(cell.byte_add(layout.app.app_ptr).cast::<c_void>())
   }
}

pub unsafe fn entity_is_live(app: *mut c_void, id: u64) -> bool {
   let Some(layout) = LAYOUT.get() else {
      return false;
   };
   let [g0, g1, g2, g3, i0, i1, i2, i3] = id.to_le_bytes();
   let id = EntityId {
      generation: u32::from_le_bytes([g0, g1, g2, g3]),
      idx:        u32::from_le_bytes([i0, i1, i2, i3]),
   };
   unsafe { is_live(app, &layout.app.entities, id) }
}

#[repr(C)]
struct Kind {
   id:     [u64; 2],
   unused: std::mem::MaybeUninit<u64>,
}

type KindFn = unsafe extern "C" fn(*const c_void) -> Kind;

const BOXED: usize = 8;

fn boxed_slots() -> Option<&'static EntitySlots> {
   let slots = &LAYOUT.get()?.app.entities;
   (slots.vacant < BOXED
      && slots.generation + size_of::<u32>() <= BOXED
      && slots.stride == BOXED + size_of::<[usize; 2]>())
   .then_some(slots)
}

pub fn knows_entities() -> bool {
   boxed_slots().is_some()
}

pub unsafe fn entities_of(app: *mut c_void, wanted: [u64; 2]) -> Vec<(u64, [u64; 2])> {
   const KIND_FN: usize = 3;
   let Some(slots) = boxed_slots().filter(|_| !app.is_null()) else {
      return Vec::new();
   };
   let (first, len) = unsafe {
      let map = app.cast::<usize>().byte_add(slots.app_entities);
      (map.byte_add(slots.ptr).cast::<*const u8>().read(), map.byte_add(slots.len).read())
   };
   if first.is_null() || len > isize::MAX as usize / slots.stride {
      return Vec::new();
   }
   (0..len)
      .filter_map(|idx| unsafe {
         let slot = first.add(idx * slots.stride);
         if slot.add(slots.vacant).read() & slots.vacant_mask != 0 {
            return None;
         }
         let [value, methods] = slot.add(BOXED).cast::<[*const c_void; 2]>().read();
         if value.is_null() || methods.is_null() {
            return None;
         }
         let ask = methods.cast::<Option<KindFn>>().add(KIND_FN).read()?;
         let kind = ask(value).id;
         let mut sorted = kind;
         sorted.sort_unstable();
         let id = EntityId {
            generation: slot.add(slots.generation).cast::<u32>().read_unaligned(),
            idx:        u32::try_from(idx).ok()?,
         };
         (sorted == wanted).then(|| (id.to_id(), kind))
      })
      .collect()
}

pub fn register(target: Target, entity: EntityId) {
   if APP.get().is_some() {
      queue().register(target, entity);
   }
}

pub fn watch(target: Target) {
   queue().watch(target);
}

pub fn invalidate(targets: &[Target]) -> bool {
   invalidate_with(|queue| queue.enqueue(targets))
}

fn invalidate_with(enqueue: impl FnOnce(&mut Queue) -> Enqueue) -> bool {
   let Some(wake) = WAKE.get() else { return false };
   let mut queue = queue();
   match enqueue(&mut queue) {
      Enqueue::Unavailable => false,
      Enqueue::NotShown | Enqueue::Coalesced => true,
      Enqueue::Post => post(wake, &mut queue),
   }
}

#[cfg(target_os = "linux")]
pub fn invalidate_all() {
   if !invalidate_with(|queue| queue.enqueue_matching(|_| true)) {
      log::debug!("targeted GPUI redraw: nothing on screen to repaint");
   }
}

pub fn retry_soon() {
   if let Some(wake) = WAKE.get() {
      let _ = wake.retry();
   }
}

pub fn kick() -> bool {
   let Some(wake) = WAKE.get() else { return false };
   let mut queue = queue();
   mem::replace(&mut queue.wake_pending, true) || post(wake, &mut queue)
}

pub fn invalidate_or_fallback(targets: &[Target]) {
   if !invalidate(targets) {
      crate::accessories::invalidate_discord_windows();
   }
}

pub fn invalidate_composers_or_fallback() {
   if !invalidate_with(Queue::invalidate_composers) {
      crate::accessories::invalidate_discord_windows();
   }
}

static LIST_WINDOW: AtomicUsize = AtomicUsize::new(0);

pub fn remember_list_window(window: *mut c_void) {
   LIST_WINDOW.store(window.addr(), Ordering::Relaxed);
}

pub unsafe fn capture_known(target: Target, args: &[usize]) {
   let window = LIST_WINDOW.load(Ordering::Relaxed);
   if window != 0 && args.contains(&window) {
      unsafe { capture(target, ptr::with_exposed_provenance_mut(window)) };
   }
}

pub fn capture_listed(target: Target) {
   let window = LIST_WINDOW.load(Ordering::Relaxed);
   match (window != 0).then(|| checked_view(window)).flatten() {
      Some(entity) => register(target, entity),
      None => queue().lose(target),
   }
}

pub fn listed_window() -> Option<*mut c_void> {
   let window = LIST_WINDOW.load(Ordering::Relaxed);
   (window != 0 && checked_view(window).is_some()).then(|| ptr::with_exposed_provenance_mut(window))
}

fn checked_view(window: usize) -> Option<EntityId> {
   const MOST_NESTED: usize = 1024;
   let view = &LAYOUT.get()?.view;
   let word = |at: usize| {
      let bytes = phoenix_hook::x86::read_memory(at, size_of::<usize>())?;
      Some(usize::from_ne_bytes(bytes.try_into().ok()?))
   };
   let entities = word(window.checked_add(view.entity_stack_ptr)?)?;
   let last = word(window.checked_add(view.entity_stack_len)?)?
      .checked_sub(1)
      .filter(|&last| entities != 0 && last < MOST_NESTED)?;
   let at = entities.checked_add(last * size_of::<EntityId>())?;
   let bytes = phoenix_hook::x86::read_memory(at, size_of::<EntityId>())?;
   let (generation, idx) = bytes.split_first_chunk::<4>()?;
   Some(EntityId {
      generation: u32::from_ne_bytes(*generation),
      idx:        u32::from_ne_bytes(idx.try_into().ok()?),
   })
}

pub unsafe fn capture(target: Target, window: *mut c_void) {
   match unsafe { read_current_view(window) } {
      Some(entity) => register(target, entity),
      None => queue().lose(target),
   }
}

fn post(wake: &transport::Wake, queue: &mut Queue) -> bool {
   if wake.post() {
      true
   } else {
      queue.pending.clear();
      queue.wake_pending = false;
      false
   }
}

enum Borrow {
   Ready(AppGuard),
   Busy,
   Gone,
}

struct AppGuard {
   layout: &'static Layout,
   cell:   *mut usize,
   app:    *mut c_void,
}

impl AppGuard {
   const fn acquire(layout: &'static Layout, app: &App) -> Borrow {
      let cell = ptr::with_exposed_provenance_mut::<usize>(app.cell);
      let fields = &layout.app;
      unsafe {
         let strong = cell;
         let count = strong.read();
         if count == 0 || count == usize::MAX {
            return Borrow::Gone;
         }
         let flag = cell.byte_add(fields.borrow_flag).cast::<isize>();
         if flag.read() != 0 {
            return Borrow::Busy;
         }
         let app = cell.byte_add(fields.app_ptr).cast::<c_void>();
         if cell.byte_add(fields.quitting).cast::<u8>().read() != 0 {
            return Borrow::Gone;
         }
         strong.write(count + 1);
         flag.write(-1);
         Borrow::Ready(Self { layout, cell, app })
      }
   }

   fn notify(&self, mut entities: HashSet<EntityId>) -> (HashSet<EntityId>, bool) {
      let layout = self.layout;
      unsafe {
         let dead = remove_dead(&mut entities, |id| is_live(self.app, &layout.app.entities, id));
         if entities.is_empty() {
            return (dead, false);
         }
         let notified = self.update(|app| {
            for id in entities {
               (layout.notify)(app, id.generation, id.idx);
            }
         });
         (dead, notified)
      }
   }

   fn update(&self, change: impl FnOnce(*mut c_void)) -> bool {
      let layout = self.layout;
      unsafe {
         let depth = self.app.cast::<usize>().byte_add(layout.app.update_depth);
         let Some(next) = depth.read().checked_add(1) else {
            return false;
         };
         depth.write(next);
         change(self.app);
         (layout.finish_update)(self.app);
         let arg = match layout.app.post_update_arg {
            PostUpdateArg::App => self.app,
            PostUpdateArg::AppThis => {
               self
                  .app
                  .byte_add(layout.app.app_this)
                  .cast::<*mut c_void>()
                  .read()
            },
         };
         (layout.post_update)(arg);
         true
      }
   }
}

impl Drop for AppGuard {
   fn drop(&mut self) {
      let fields = &self.layout.app;
      unsafe {
         self
            .cell
            .byte_add(fields.borrow_flag)
            .cast::<isize>()
            .write(0);
         let strong = self.cell;
         let count = strong.read() - 1;
         strong.write(count);
         if count == 0 {
            (self.layout.strong_drop)(&raw const self.cell);
         }
      }
   }
}

const unsafe fn is_live(app: *mut c_void, slots: &EntitySlots, id: EntityId) -> bool {
   let idx = id.idx as usize;
   unsafe {
      let map = app.cast::<usize>().byte_add(slots.app_entities);
      if idx >= map.byte_add(slots.len).read() {
         return false;
      }
      let ptr = map.byte_add(slots.ptr).cast::<*const u8>().read();
      let Some(offset) = idx.checked_mul(slots.stride) else {
         return false;
      };
      if ptr.is_null() || offset > isize::MAX as usize - slots.stride {
         return false;
      }
      let slot = ptr.add(offset);
      slot.add(slots.vacant).read() & slots.vacant_mask == 0
         && slot.add(slots.generation).cast::<u32>().read_unaligned() == id.generation
   }
}

fn drain() {
   let (Some(layout), Some(app), Some(wake)) = (LAYOUT.get(), APP.get(), WAKE.get()) else {
      return;
   };
   if app.thread != std::thread::current().id() {
      return;
   }
   #[cfg(x86_desktop)]
   {
      let rows = crate::members::rows_cache::flush();
      if !rows.is_empty() {
         queue().pending.extend(rows.into_iter().map(|(generation, idx)| EntityId { generation, idx }));
      }
   }

   #[cfg(all(target_os = "linux", x86_desktop))]
   if crate::clipboard::waiting() {
      match AppGuard::acquire(layout, app) {
         Borrow::Ready(app) => unsafe { crate::clipboard::flush(app.app) },
         Borrow::Busy => {
            if !wake.retry() {
               crate::clipboard::give_up();
            }
         },
         Borrow::Gone => crate::clipboard::give_up(),
      }
   }

   #[cfg(x86_desktop)]
   if crate::picture_cache::waiting() {
      match AppGuard::acquire(layout, app) {
         Borrow::Ready(app) => {
            app.update(crate::picture_cache::free);
         },
         Borrow::Busy => {
            wake.retry();
         },
         Borrow::Gone => {},
      }
   }

   #[cfg(all(windows, x86_desktop))]
   if crate::voice_request::waiting() {
      match AppGuard::acquire(layout, app) {
         Borrow::Ready(app) => {
            app.update(|app| unsafe { crate::voice_request::run(app) });
         },
         Borrow::Busy => {
            wake.retry();
         },
         Borrow::Gone => crate::voice_request::give_up(),
      }
   }

   {
      let mut queue = queue();
      if queue.pending.is_empty() {
         queue.wake_pending = false;
         drop(queue);
         return;
      }
      drop(queue);
   }
   let fallback = match AppGuard::acquire(layout, app) {
      Borrow::Ready(app) => {
         let batch = mem::take(&mut queue().pending);
         let (dead, notified) = app.notify(batch);
         drop(app);
         let works = REACHED.fetch_or(notified, Ordering::Relaxed) || notified;
         let mut queue = queue();
         queue.prune(&dead);
         let post_failed = queue.complete() && !post(wake, &mut queue);
         drop(queue);
         post_failed || !works
      },
      Borrow::Busy => {
         if wake.retry() {
            false
         } else {
            !post(wake, &mut queue())
         }
      },
      Borrow::Gone => {
         *queue() = Queue::default();
         true
      },
   };
   if fallback {
      crate::accessories::invalidate_discord_windows();
   }
}

#[cfg(windows)]
mod transport {
   use super::{
      c_void,
      drain,
      ptr,
   };

   pub(super) struct Wake(isize);

   const HWND_MESSAGE: isize = -3;
   const WM_VELACORD_NOTIFY: u32 = 0x0400 + 0x42;
   const WM_TIMER: u32 = 0x0113;
   const RETRY_TIMER: usize = 1;
   const RETRY_MS: u32 = 10;

   #[repr(C)]
   struct WindowClass {
      style:        u32,
      proc:         unsafe extern "system" fn(isize, u32, usize, isize) -> isize,
      class_extra:  i32,
      window_extra: i32,
      instance:     *mut c_void,
      icon:         isize,
      cursor:       isize,
      background:   isize,
      menu:         *const u16,
      name:         *const u16,
   }

   #[link(name = "kernel32")]
   unsafe extern "system" {
      fn GetModuleHandleW(name: *const u16) -> *mut c_void;
   }

   #[link(name = "user32")]
   unsafe extern "system" {
      fn RegisterClassW(class: *const WindowClass) -> u16;
      fn CreateWindowExW(
         ex_style: u32,
         class: *const u16,
         name: *const u16,
         style: u32,
         x: i32,
         y: i32,
         width: i32,
         height: i32,
         parent: isize,
         menu: isize,
         instance: *mut c_void,
         param: *const c_void,
      ) -> isize;
      fn DefWindowProcW(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> isize;
      fn PostMessageW(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> i32;
      fn SetTimer(
         hwnd: isize,
         id: usize,
         elapsed: u32,
         proc: Option<unsafe extern "system" fn(isize, u32, usize, u32)>,
      ) -> usize;
      fn KillTimer(hwnd: isize, id: usize) -> i32;
   }

   fn create_wake_window() -> isize {
      let instance = unsafe { GetModuleHandleW(ptr::null()) };
      let name = "VelacordRedraw\0".encode_utf16().collect::<Vec<_>>();
      let class = WindowClass {
         style: 0,
         proc: window_proc,
         class_extra: 0,
         window_extra: 0,
         instance,
         icon: 0,
         cursor: 0,
         background: 0,
         menu: ptr::null(),
         name: name.as_ptr(),
      };
      unsafe {
         let atom = RegisterClassW(&raw const class);
         if atom == 0 {
            return 0;
         }
         CreateWindowExW(
            0,
            name.as_ptr(),
            ptr::null(),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            0,
            instance,
            ptr::null(),
         )
      }
   }

   impl Wake {
      pub(super) fn new() -> Option<Self> {
         let hwnd = create_wake_window();
         (hwnd != 0).then_some(Self(hwnd))
      }

      pub(super) fn post(&self) -> bool {
         (unsafe { PostMessageW(self.0, WM_VELACORD_NOTIFY, 0, 0) }) != 0
      }

      pub(super) fn retry(&self) -> bool {
         (unsafe { SetTimer(self.0, RETRY_TIMER, RETRY_MS, None) }) != 0
      }
   }

   unsafe extern "system" fn window_proc(
      hwnd: isize,
      msg: u32,
      wparam: usize,
      lparam: isize,
   ) -> isize {
      if super::WAKE.get().is_some_and(|wake| wake.0 == hwnd) {
         if msg == WM_VELACORD_NOTIFY {
            drain();
            return 0;
         }
         if msg == WM_TIMER && wparam == RETRY_TIMER {
            unsafe { KillTimer(hwnd, RETRY_TIMER) };
            drain();
            return 0;
         }
      }
      unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
   }
}

#[cfg(target_os = "macos")]
mod transport {
   use super::{
      c_void,
      drain,
      ptr,
   };

   unsafe extern "C" {
      static _dispatch_main_q: u8;
      fn dispatch_async_f(queue: *const u8, ctx: *mut c_void, callback: extern "C" fn(*mut c_void));
      fn dispatch_after_f(
         when: u64,
         queue: *const u8,
         ctx: *mut c_void,
         callback: extern "C" fn(*mut c_void),
      );
      fn dispatch_time(when: u64, delta: i64) -> u64;
   }

   pub(super) struct Wake(usize);

   impl Wake {
      pub(super) fn new() -> Option<Self> {
         unsafe {
            (libc::pthread_main_np() != 0)
               .then_some(Self((&raw const _dispatch_main_q).expose_provenance()))
         }
      }

      pub(super) fn post(&self) -> bool {
         unsafe {
            dispatch_async_f(
               ptr::with_exposed_provenance(self.0),
               ptr::null_mut(),
               callback,
            );
         }
         true
      }

      pub(super) fn retry(&self) -> bool {
         unsafe {
            dispatch_after_f(
               dispatch_time(0, 10_000_000),
               ptr::with_exposed_provenance(self.0),
               ptr::null_mut(),
               callback,
            );
         }
         true
      }
   }

   extern "C" fn callback(_: *mut c_void) {
      drain();
   }
}

#[cfg(target_os = "linux")]
mod transport {
   use std::{
      os::fd::{
         AsRawFd,
         FromRawFd,
         OwnedFd,
         RawFd,
      },
      sync::OnceLock,
   };

   use phoenix_hook::image::Image;
   use phoenix_sigs::locate::gpui::LinuxEventLoop;

   use super::{
      APP,
      WAKE,
      c_void,
      drain,
      mem,
   };

   type Dispatch =
      unsafe extern "C" fn(*mut c_void, *const c_void, u64, u32, *mut c_void) -> *mut c_void;

   static ORIGINAL: OnceLock<Dispatch> = OnceLock::new();
   static OFFSETS: OnceLock<LinuxEventLoop> = OnceLock::new();

   pub(super) fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
      let offsets = match crate::located::LINUX_EVENT_LOOP.get(ix) {
         Ok(found) => found,
         Err(err) => {
            log::warn!("targeted GPUI redraw: {err}");
            return;
         },
      };
      let _ = OFFSETS.set(offsets);
      if let Some(original) = unsafe {
         crate::hook::<Dispatch>(
            image,
            offsets.dispatch_events,
            detour as *const () as usize,
            "calloop redraw wake",
         )
      } {
         let _ = ORIGINAL.set(original);
      }
   }

   unsafe extern "C" fn detour(
      out: *mut c_void,
      data: *const c_void,
      seconds: u64,
      nanos: u32,
      state: *mut c_void,
   ) -> *mut c_void {
      let ui_thread = APP
         .get()
         .is_some_and(|app| app.thread == std::thread::current().id());
      if ui_thread
         && WAKE.get().is_none()
         && let Some(offsets) = OFFSETS.get()
      {
         if let Some(wake) = unsafe { create_wake(data, offsets) } {
            let _ = WAKE.set(wake);
         }
      }

      let result = unsafe { (ORIGINAL.wait())(out, data, seconds, nanos, state) };
      if ui_thread && let Some(wake) = WAKE.get() {
         let posted = read_ready(&wake.event);
         let retry = read_ready(&wake.timer);
         if posted || retry {
            drain();
         }
      }
      result
   }

   pub(super) struct Wake {
      event: OwnedFd,
      timer: OwnedFd,
   }

   unsafe fn create_wake(data: *const c_void, offsets: &LinuxEventLoop) -> Option<Wake> {
      if data.is_null() {
         return None;
      }
      let epoll = unsafe {
         let inner = data
            .byte_add(offsets.loop_inner)
            .cast::<*const c_void>()
            .read();
         if inner.is_null() {
            return None;
         }
         let poller = inner
            .byte_add(offsets.poller_rc)
            .cast::<*const c_void>()
            .read();
         if poller.is_null() {
            return None;
         }
         poller.byte_add(offsets.epoll_fd).cast::<RawFd>().read()
      };
      if epoll < 0 {
         return None;
      }
      let (event, timer) = unsafe {
         let event = libc::eventfd(0, libc::EFD_NONBLOCK | libc::EFD_CLOEXEC);
         if event < 0 {
            return None;
         }
         let event = OwnedFd::from_raw_fd(event);
         let timer = libc::timerfd_create(
            libc::CLOCK_MONOTONIC,
            libc::TFD_NONBLOCK | libc::TFD_CLOEXEC,
         );
         if timer < 0 {
            return None;
         }
         (event, OwnedFd::from_raw_fd(timer))
      };
      for fd in [&event, &timer] {
         let mut entry = libc::epoll_event {
            events: libc::EPOLLIN.cast_unsigned(),
            u64:    u64::MAX,
         };
         if unsafe { libc::epoll_ctl(epoll, libc::EPOLL_CTL_ADD, fd.as_raw_fd(), &raw mut entry) }
            != 0
         {
            return None;
         }
      }
      Some(Wake { event, timer })
   }

   impl Wake {
      pub(super) fn post(&self) -> bool {
         let increment = 1_u64;
         (unsafe {
            libc::write(
               self.event.as_raw_fd(),
               (&raw const increment).cast(),
               size_of::<u64>(),
            )
         }) == 8
      }

      pub(super) fn retry(&self) -> bool {
         let timer = libc::itimerspec {
            it_interval: libc::timespec {
               tv_sec:  0,
               tv_nsec: 0,
            },
            it_value:    libc::timespec {
               tv_sec:  0,
               tv_nsec: 10_000_000,
            },
         };
         (unsafe {
            libc::timerfd_settime(
               self.timer.as_raw_fd(),
               0,
               &raw const timer,
               std::ptr::null_mut(),
            )
         }) == 0
      }
   }

   fn read_ready(fd: &OwnedFd) -> bool {
      let mut count = mem::MaybeUninit::<u64>::uninit();
      (unsafe { libc::read(fd.as_raw_fd(), count.as_mut_ptr().cast(), size_of::<u64>()) }) == 8
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   const KEY: Target = Target::Composer {
      client:  1,
      channel: 2,
   };
   const OTHER: Target = Target::Composer {
      client:  1,
      channel: 3,
   };

   const fn entity(idx: u32) -> EntityId {
      EntityId { generation: 1, idx }
   }

   #[test]
   fn coalesces_through_drain_and_fans_out_to_popouts() {
      let mut queue = Queue::default();
      assert_eq!(queue.enqueue(&[KEY]), Enqueue::Unavailable);
      queue.register(KEY, entity(1));
      queue.register(KEY, entity(2));
      queue.register(OTHER, entity(3));
      assert!(matches!(queue.enqueue(&[KEY]), Enqueue::Post));
      assert!(matches!(queue.enqueue(&[KEY]), Enqueue::Coalesced));
      assert_eq!(
         mem::take(&mut queue.pending),
         HashSet::from([entity(1), entity(2)])
      );
      assert!(matches!(queue.enqueue(&[OTHER]), Enqueue::Coalesced));
      assert!(queue.complete());
      assert_eq!(mem::take(&mut queue.pending), HashSet::from([entity(3)]));
      assert!(!queue.complete());
      assert!(matches!(queue.enqueue(&[KEY]), Enqueue::Post));
   }

   #[test]
   fn a_view_that_is_not_shown_needs_no_redraw() {
      let mut queue = Queue::default();
      assert_eq!(queue.enqueue(&[Target::Messages]), Enqueue::Unavailable);
      queue.watch(Target::Messages);
      assert_eq!(queue.enqueue(&[Target::Messages]), Enqueue::NotShown);
      assert_eq!(queue.enqueue(&[Target::Messages, Target::Voice]), Enqueue::Unavailable);
      queue.register(Target::Voice, entity(1));
      assert_eq!(queue.enqueue(&[Target::Messages, Target::Voice]), Enqueue::Post);
      queue.prune(&HashSet::from([entity(1)]));
      assert_eq!(queue.enqueue(&[Target::Messages, Target::Voice]), Enqueue::NotShown);
      assert!(queue.pending.is_empty());
   }

   #[test]
   fn a_view_drawn_without_a_known_entity_still_redraws_everything() {
      let mut queue = Queue::default();
      queue.register(Target::Channels, entity(1));
      queue.prune(&HashSet::from([entity(1)]));
      queue.lose(Target::Channels);
      assert_eq!(queue.enqueue(&[Target::Channels]), Enqueue::Unavailable);
      queue.register(Target::Channels, entity(2));
      assert_eq!(queue.enqueue(&[Target::Channels]), Enqueue::Post);
      queue.register(Target::Overlays, entity(3));
      queue.prune(&HashSet::from([entity(3)]));
      assert_eq!(queue.enqueue(&[Target::Overlays]), Enqueue::Unavailable);
   }

   #[test]
   fn a_view_pushed_out_by_others_still_redraws_everything() {
      let mut queue = Queue::default();
      queue.register(Target::Messages, entity(0));
      for guild in 1..=MAX_REGISTRATIONS {
         queue.register(Target::ServerTooltip(guild as u64), entity(guild as u32));
      }
      assert_eq!(queue.enqueue(&[Target::Messages]), Enqueue::Unavailable);
   }

   #[test]
   fn invalidates_all_composers_only() {
      let mut queue = Queue::default();
      assert!(matches!(queue.invalidate_composers(), Enqueue::Unavailable));
      queue.register(KEY, entity(1));
      queue.register(KEY, entity(2));
      queue.register(OTHER, entity(3));
      queue.register(Target::Settings, entity(4));
      assert!(matches!(queue.invalidate_composers(), Enqueue::Post));
      assert!(matches!(queue.invalidate_composers(), Enqueue::Coalesced));
      assert_eq!(queue.pending, HashSet::from([entity(1), entity(2), entity(3)]));
   }

   #[test]
   fn isolates_server_tooltips_by_guild() {
      let mut queue = Queue::default();
      let guild = Target::ServerTooltip(1);
      let other = Target::ServerTooltip(2);
      queue.register(guild, entity(1));
      queue.register(other, entity(2));
      queue.register(Target::ServerRail, entity(3));
      assert!(matches!(queue.enqueue(&[guild]), Enqueue::Post));
      assert_eq!(mem::take(&mut queue.pending), HashSet::from([entity(1)]));
      assert!(matches!(queue.enqueue(&[other]), Enqueue::Coalesced));
      assert_eq!(queue.pending, HashSet::from([entity(2)]));
   }

   #[test]
   fn registry_and_queue_are_bounded() {
      let mut queue = Queue::default();
      for idx in 0..u32::try_from(MAX_REGISTRATIONS).unwrap() {
         queue.register(KEY, entity(idx));
      }
      assert!(matches!(queue.enqueue(&[KEY]), Enqueue::Post));
      queue.register(OTHER, entity(u32::MAX));
      assert_eq!(queue.registrations.len(), MAX_REGISTRATIONS);
      assert!(matches!(queue.enqueue(&[OTHER]), Enqueue::Unavailable));
      assert_eq!(queue.pending.len(), MAX_PENDING);
      queue.prune(&HashSet::from([entity(0), entity(1)]));
      assert_eq!(queue.registrations.len(), MAX_REGISTRATIONS - 1);
      assert!(matches!(queue.enqueue(&[OTHER]), Enqueue::Coalesced));
   }

   #[test]
   fn member_rows_evict_each_other_first() {
      let mut queue = Queue::default();
      queue.register(KEY, entity(u32::MAX));
      for idx in 0..u32::try_from(MAX_MEMBER_ROWS + 10).unwrap() {
         queue.register(Target::Members, entity(idx));
      }
      assert_eq!(queue.registrations.len(), MAX_MEMBER_ROWS + 1);
      assert_eq!(queue.registrations[0], (KEY, entity(u32::MAX)));
      assert!(!queue.registrations.contains(&(Target::Members, entity(9))));
      assert!(queue.registrations.contains(&(Target::Members, entity(10))));
      assert!(matches!(queue.enqueue(&[Target::Members]), Enqueue::Post));
      assert_eq!(queue.pending.len(), MAX_MEMBER_ROWS);
   }

   #[test]
   fn sidebar_union_uses_one_mounted_target_and_rests_after_pruning() {
      let mut queue = Queue::default();
      let id = entity(1);
      let targets = &[Target::Members, Target::Dms];
      queue.register(Target::Dms, id);
      queue.register(Target::Dms, id);
      assert_eq!(queue.registrations.len(), 1);
      assert!(matches!(queue.enqueue(targets), Enqueue::Post));
      assert_eq!(queue.pending, HashSet::from([id]));

      queue.register(Target::Members, id);
      assert_eq!(queue.registrations.len(), 2);
      assert!(matches!(queue.enqueue(targets), Enqueue::Coalesced));
      assert_eq!(queue.pending, HashSet::from([id]));
      let mut batch = mem::take(&mut queue.pending);
      let dead = remove_dead(&mut batch, |_| false);
      assert!(batch.is_empty());
      assert_eq!(dead, HashSet::from([id]));
      queue.prune(&dead);
      assert!(!queue.complete());
      assert_eq!(queue.enqueue(targets), Enqueue::NotShown);
      queue.lose(Target::Dms);
      assert_eq!(queue.enqueue(targets), Enqueue::Unavailable);
   }
}
