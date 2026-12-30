#[cfg_attr(target_os = "linux", path = "redraw/wake/linux.rs")]
#[cfg_attr(target_os = "macos", path = "redraw/wake/macos.rs")]
#[cfg_attr(windows, path = "redraw/wake/windows.rs")]
mod wake;

mod app;
#[cfg(x86_desktop)] mod errands;
mod queue;

use std::{
   ffi::c_void,
   ptr,
   sync::{
      Mutex,
      OnceLock,
      atomic::{
         AtomicUsize,
         Ordering,
      },
   },
};

use phoenix_hook::image::Image;

pub use self::queue::{
   EntityNumber,
   Target,
};
use self::{
   app::{
      App,
      Places,
      Turn,
   },
   queue::{
      Asked,
      Queue,
   },
   wake::Wake,
};
use crate::{
   accessories,
   host::peek,
   located::{
      self,
      LazyMap,
   },
   switches::{
      Flag,
      locked,
   },
};

static PLACES: OnceLock<Places> = OnceLock::new();
static APP: OnceLock<App> = OnceLock::new();
static WAKE: OnceLock<Wake> = OnceLock::new();
static QUEUE: Mutex<Option<Queue>> = Mutex::new(None);
static WORKS: Flag = Flag::off();

fn with_queue<T>(work: impl FnOnce(&mut Queue) -> T) -> T {
   work(locked(&QUEUE).get_or_insert_default())
}

#[cfg_attr(
   not(target_os = "linux"),
   expect(
      unused_variables,
      reason = "only Linux wakes Discord through its own code"
   )
)]
pub fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
   let view = located::VIEW_NOTIFY.get(ix);
   let places = view.and_then(|view| Ok(Places::new(view, located::APP_BORROW.get(ix)?)));
   match places {
      Ok(places) => {
         PLACES.get_or_init(|| places);
         #[cfg(target_os = "linux")]
         wake::install(image, ix);
      },
      Err(err) => log::warn!("redrawing single parts: {err}"),
   }
}

pub fn available() -> bool {
   PLACES.get().is_some()
}

pub fn window_of_composer() -> Option<usize> {
   PLACES.get().map(|places| places.view.composer)
}

pub fn knows_entities() -> bool {
   PLACES.get().and_then(Places::boxed_entities).is_some()
}

pub unsafe fn entities_of(app: *mut c_void, kind: [u64; 2]) -> Vec<(u64, [u64; 2])> {
   let entities = PLACES.get().and_then(Places::boxed_entities);
   entities.map_or_else(Vec::new, |entities| unsafe {
      app::of_kind(app, entities, kind)
   })
}

#[cfg(all(windows, x86_desktop))]
pub unsafe fn entity_is_live(app: *mut c_void, id: u64) -> bool {
   PLACES.get().is_some_and(|places| unsafe {
      app::is_still_up(app, &places.app.entities, EntityNumber::from_id(id))
   })
}

pub unsafe fn watch_app(app: *mut c_void) {
   let Some(places) = PLACES.get().filter(|_| APP.get().is_none()) else {
      return;
   };
   let seen = unsafe { App::seen(app, &places.app) };
   let kept = seen.filter(|seen| unsafe { seen.keep() });
   if kept.is_none_or(|kept| APP.set(kept).is_err()) {
      return;
   }
   #[cfg(not(target_os = "linux"))]
   if let Some(wake) = Wake::new() {
      WAKE.get_or_init(|| wake);
   }
}

pub fn app_on_this_thread() -> Option<*mut c_void> {
   APP.get()?.pointer(&PLACES.get()?.app)
}

pub unsafe fn view_on_screen(window: *mut c_void) -> Option<EntityNumber> {
   let view = &PLACES.get()?.view;
   if window.is_null() {
      return None;
   }
   let (first, len) = unsafe {
      let first = window.byte_add(view.drawn.ptr);
      let len = window.byte_add(view.drawn.len);
      (
         first.cast::<*const EntityNumber>().read(),
         len.cast::<usize>().read(),
      )
   };
   let fits = isize::try_from(len.checked_mul(size_of::<EntityNumber>())?).is_ok();
   let last = len.checked_sub(1).filter(|_| fits && !first.is_null())?;
   Some(unsafe { first.add(last).read() })
}

fn looked_up(window: usize) -> Option<EntityNumber> {
   const MOST_NESTED: usize = 1024;

   let view = &PLACES.get()?.view;
   let word = |at: Option<usize>| peek::<1>(at?).map(|[word]| word);
   let first = word(window.checked_add(view.drawn.ptr))?;
   let last = word(window.checked_add(view.drawn.len))?.checked_sub(1)?;
   if first == 0 || last >= MOST_NESTED {
      return None;
   }
   let id = word(first.checked_add(last * size_of::<EntityNumber>()))?;
   Some(EntityNumber::from_id(id as u64))
}

pub fn watch(target: Target) {
   with_queue(|queue| queue.watch(target));
}

pub fn register(target: Target, entity: EntityNumber) {
   if APP.get().is_some() {
      with_queue(|queue| queue.register(target, entity));
   }
}

fn seen_at(target: Target, entity: Option<EntityNumber>) {
   match entity {
      Some(entity) => register(target, entity),
      None => with_queue(|queue| queue.lose(target)),
   }
}

pub unsafe fn capture(target: Target, window: *mut c_void) {
   seen_at(target, unsafe { view_on_screen(window) });
}

static LISTS: AtomicUsize = AtomicUsize::new(0);

fn window_of_the_lists() -> Option<usize> {
   Some(LISTS.load(Ordering::Relaxed)).filter(|&window| window != 0)
}

pub fn remember_list_window(window: *mut c_void) {
   LISTS.store(window.expose_provenance(), Ordering::Relaxed);
}

pub fn listed_window() -> Option<*mut c_void> {
   let window = window_of_the_lists()?;
   looked_up(window)?;
   Some(ptr::with_exposed_provenance_mut(window))
}

pub fn capture_listed(target: Target) {
   seen_at(target, window_of_the_lists().and_then(looked_up));
}

pub unsafe fn capture_known(target: Target, arguments: &[usize]) {
   let window = window_of_the_lists().filter(|window| arguments.contains(window));
   if let Some(window) = window {
      unsafe { capture(target, ptr::with_exposed_provenance_mut(window)) };
   }
}

fn post(wake: &Wake, queue: &mut Queue) -> bool {
   let posted = wake.post();
   if !posted {
      queue.stop_trying();
   }
   posted
}

fn ask(question: impl FnOnce(&mut Queue) -> Asked) -> bool {
   let Some(wake) = WAKE.get() else {
      return false;
   };
   with_queue(|queue| {
      match question(queue) {
         Asked::Impossible => false,
         Asked::NothingShown | Asked::AlreadyWoken => true,
         Asked::Wake => post(wake, queue),
      }
   })
}

pub fn invalidate(targets: &[Target]) -> bool {
   ask(|queue| queue.ask(targets))
}

pub fn redraw_somehow(targets: &[Target]) {
   if !invalidate(targets) {
      accessories::redraw_all_windows();
   }
}

#[cfg(x86_desktop)]
pub fn now(target: Target) {
   redraw_somehow(&[target]);
   kick();
}

pub fn invalidate_composers_or_fallback() {
   if !ask(Queue::ask_composers) {
      accessories::redraw_all_windows();
   }
}

#[cfg(target_os = "linux")]
pub fn invalidate_all() {
   if !ask(Queue::ask_all) {
      log::debug!("targeted GPUI redraw: nothing on screen to repaint");
   }
}

#[cfg(x86_desktop)]
pub fn retry_soon() {
   if let Some(wake) = WAKE.get() {
      wake.later();
   }
}

#[cfg(x86_desktop)]
pub fn kick() -> bool {
   let Some(wake) = WAKE.get() else {
      return false;
   };
   with_queue(|queue| !queue.wake() || post(wake, queue))
}

fn on_wake() {
   let (Some(places), Some(app), Some(wake)) = (PLACES.get(), APP.get(), WAKE.get()) else {
      return;
   };
   if !app.is_on_this_thread() {
      return;
   }
   #[cfg(x86_desktop)]
   {
      with_queue(|queue| queue.add(errands::changed_rows()));
      errands::run(places, app, wake);
   }
   if with_queue(Queue::is_waiting) && !draw(places, app, wake) {
      accessories::redraw_all_windows();
   }
}

fn draw(places: &'static Places, app: &App, wake: &Wake) -> bool {
   match app.borrow(places) {
      Turn::Ours(borrowed) => {
         let (drawn, dead) = borrowed.redraw(with_queue(Queue::take));
         drop(borrowed);
         if drawn {
            WORKS.turn(true);
         }
         let posted = with_queue(|queue| {
            queue.forget(&dead);
            !queue.is_waiting() || post(wake, queue)
         });
         posted && WORKS.is_on()
      },
      Turn::Busy => wake.later() || with_queue(|queue| post(wake, queue)),
      Turn::Closed => {
         *locked(&QUEUE) = None;
         false
      },
   }
}
