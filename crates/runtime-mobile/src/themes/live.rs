use std::{
   sync::{
      Mutex,
      MutexGuard,
      OnceLock,
      PoisonError,
      atomic::{
         AtomicBool,
         AtomicU8,
         Ordering,
      },
      mpsc::{
         self,
         RecvTimeoutError,
      },
   },
   thread,
   time::{
      Duration,
      Instant,
   },
};

use phoenix_sigs::locate::mobile_theme::BASES;
use phoenix_themes::mobile::{
   Base,
   Rgba,
};
use phoenix_wire::{
   HostCall,
   Value,
};

use super::tables::{
   Cell,
   Tables,
};
use crate::host::{
   self,
   Event,
   Field,
};

const fn plain(dark: bool) -> Base {
   if dark { Base::Darker } else { Base::Light }
}

pub type Painted = [Vec<Rgba>; BASES];

const STEP: Duration = Duration::from_millis(1500);
const SETTLE: Duration = Duration::from_millis(300);

static APPEARANCE: AtomicU8 = AtomicU8::new(0);

fn keep(dark: bool) {
   APPEARANCE.store(if dark { 1 } else { 2 }, Ordering::Relaxed);
}

enum Sent {
   Queued,
   NotYet,
   Missing,
}

struct Pulse {
   from:     u8,
   dark:     bool,
   painted:  Box<Painted>,
   deadline: Instant,
}

enum Step {
   Idle,
   Away(Pulse),
   Back {
      pulse: Pulse,
      to:    u8,
   },
   Settle {
      painted: Box<Painted>,
      until:   Instant,
   },
}

struct Live {
   step:    Step,
   next:    Option<Box<Painted>>,
   pending: bool,
   checked: bool,
   interim: Option<bool>,
}

static LIVE: Mutex<Live> = Mutex::new(Live::new());
static BUSY: AtomicBool = AtomicBool::new(true);
static WAKE_ON_RENDER: AtomicBool = AtomicBool::new(false);

static BASE: AtomicU8 = AtomicU8::new(u8::MAX);

fn live() -> MutexGuard<'static, Live> {
   LIVE.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn show(painted: Painted) {
   live().next = Some(Box::new(painted));
   BUSY.store(true, Ordering::Release);
   crate::bridge::wake();
}

pub fn appeared(tables: &Tables, dark: bool) {
   keep(dark);
   live().appeared(Instant::now(), tables);
   BUSY.store(true, Ordering::Release);
}

pub fn names_loaded() {
   if BUSY.load(Ordering::Acquire) {
      crate::bridge::wake();
   }
}

pub fn interim(dark: bool) -> bool {
   live().interim == Some(dark)
}

pub fn rendered() {
   if WAKE_ON_RENDER.swap(false, Ordering::AcqRel) {
      crate::bridge::wake();
   }
}

pub fn tick(tables: &Tables) {
   if !BUSY.load(Ordering::Acquire) {
      return;
   }
   let cell = unsafe { tables.cell() };
   let mut live = live();
   let pending = live.pending;
   if !live.checked
      && let Some(cell) = cell
   {
      live.checked = true;
      if (cell.tag != 0 || tables.is_stock(cell.colors)) && live.next.is_none() {
         let copies = Base::ALL.map(|base| tables.read(base.index()));
         if copies != *tables.map.stock() {
            live.next = Some(Box::new(copies));
         }
      }
   }
   live.advance(cell, Instant::now(), tables);
   let busy = live.busy();
   let now_pending = live.pending;
   drop(live);
   if !busy
      && let Some(cell) = cell
      && BASE.swap(cell.base, Ordering::AcqRel) != cell.base
   {
      crate::settings::refresh();
   }
   if !busy {
      WAKE_ON_RENDER.store(false, Ordering::Release);
   }
   BUSY.store(busy, Ordering::Release);
   if now_pending != pending {
      if now_pending {
         phoenix_runtime::request_restart("Themes");
      } else {
         phoenix_runtime::cancel_restart("Themes");
      }
      crate::settings::refresh();
   }
}

impl Live {
   const fn new() -> Self {
      Self {
         step:    Step::Idle,
         next:    None,
         pending: false,
         checked: false,
         interim: None,
      }
   }

   const fn busy(&self) -> bool {
      !matches!(self.step, Step::Idle) || self.next.is_some() || !self.checked
   }

   fn advance(&mut self, cell: Option<Cell>, now: Instant, tables: &Tables) {
      match std::mem::replace(&mut self.step, Step::Idle) {
         Step::Idle => {
            if let Some(painted) = self.next.take() {
               self.start(cell, painted, now, tables);
            }
         },
         Step::Away(pulse) => {
            if let Some(cell) = cell.filter(|cell| cell.base != pulse.from) {
               let dark = system_dark().unwrap_or(pulse.dark);
               let to = if dark == pulse.dark {
                  pulse.from
               } else {
                  cell.base
               };
               appear(dark);
               let deadline = now + STEP;
               wake_by(deadline);
               self.step = Step::Back {
                  pulse: Pulse { deadline, ..pulse },
                  to,
               };
            } else if now >= pulse.deadline {
               log::warn!(
                  "themes: Discord did not redraw, so the change shows as it redraws and fully \
                   after a restart"
               );
               appear(system_dark().unwrap_or(pulse.dark));
               self.pending = true;
               self.finish(&pulse, tables);
            } else {
               wake_by(pulse.deadline);
               self.step = Step::Away(pulse);
            }
         },
         Step::Settle { painted, until } => {
            match self.next.take() {
               Some(newer) => self.start(cell, newer, now, tables),
               None => self.pulse(cell, painted, now, until, tables),
            }
         },
         Step::Back { pulse, to } => {
            if cell.is_some_and(|cell| cell.base == to) {
               self.pending = false;
               if to != pulse.from && self.next.is_none() {
                  self.next = Some(pulse.painted.clone());
               }
               self.finish(&pulse, tables);
            } else if now >= pulse.deadline {
               log::warn!("themes: Discord did not redraw for the real appearance");
               self.pending = true;
               self.finish(&pulse, tables);
            } else {
               wake_by(pulse.deadline);
               self.step = Step::Back { pulse, to };
            }
         },
      }
      if self.next.is_some() && matches!(self.step, Step::Idle) && host::table().is_some() {
         wake_by(now);
      }
   }

   fn start(&mut self, cell: Option<Cell>, painted: Box<Painted>, now: Instant, tables: &Tables) {
      write(tables, &painted);
      self.pulse(cell, painted, now, now + SETTLE, tables);
   }

   fn pulse(
      &mut self,
      cell: Option<Cell>,
      painted: Box<Painted>,
      now: Instant,
      settle: Instant,
      tables: &Tables,
   ) {
      let Some(cell) = cell else {
         return;
      };
      let Some(dark) = system_dark() else {
         self.pending = true;
         return;
      };
      if usize::from(cell.base) != plain(dark).index() {
         if now < settle {
            wake_by(settle);
            self.step = Step::Settle {
               painted,
               until: settle,
            };
         } else {
            self.pending = true;
         }
         return;
      }
      match appear(!dark) {
         Sent::Queued => {},
         Sent::NotYet => {
            self.next = Some(painted);
            return;
         },
         Sent::Missing => {
            self.pending = true;
            return;
         },
      }
      copy_over(tables, cell.base);
      self.interim = Some(!dark);
      let deadline = now + STEP;
      wake_by(deadline);
      self.step = Step::Away(Pulse {
         from: cell.base,
         dark,
         painted,
         deadline,
      });
   }

   fn finish(&mut self, pulse: &Pulse, tables: &Tables) {
      write(tables, &pulse.painted);
      self.interim = None;
   }

   fn appeared(&mut self, now: Instant, tables: &Tables) {
      let pulse = match std::mem::replace(&mut self.step, Step::Idle) {
         Step::Away(pulse) | Step::Back { pulse, .. } => pulse,
         waiting => {
            self.step = waiting;
            return;
         },
      };
      self.next.get_or_insert_with(|| pulse.painted.clone());
      self.finish(&pulse, tables);
      wake_by(now);
   }
}

fn write(tables: &Tables, painted: &Painted) {
   unsafe { tables.write(painted) };
}

fn copy_over(tables: &Tables, from: u8) {
   unsafe { tables.copy_over(usize::from(from)) };
}

fn appear(dark: bool) -> Sent {
   let Some(table) = host::table() else {
      return Sent::NotYet;
   };
   let (Some(event), Some(key)) = (table.event(Event::Appearance), table.key(Field::Dark)) else {
      return Sent::Missing;
   };
   let mut frame = HostCall {
      module: 0,
      method: event,
      args:   Value::Obj(vec![(key, Value::Bool(dark))]),
      body:   Vec::new(),
   }
   .encode();
   if let Some(kind) = frame.first_mut() {
      *kind = 3;
   }
   crate::bridge::defer_here(frame);
   Sent::Queued
}

fn system_dark() -> Option<bool> {
   #[cfg(target_os = "android")]
   if let Some(dark) = night_mode() {
      keep(dark);
      return Some(dark);
   }
   match APPEARANCE.load(Ordering::Relaxed) {
      1 => Some(true),
      2 => Some(false),
      _ => None,
   }
}

fn wake_by(at: Instant) {
   WAKE_ON_RENDER.store(true, Ordering::Release);
   wake_at(at);
}

#[cfg(target_os = "android")]
fn night_mode() -> Option<bool> {
   use std::ptr;

   use crate::jvm::{
      self,
      Class,
      class,
      jni,
      signature,
   };

   const RESOURCES: Class = class!(android::content::res::Resources);
   const CONFIGURATION: Class = class!(android::content::res::Configuration);
   const NIGHT_MASK: i32 = 0x30;
   const NIGHT_YES: i32 = 0x20;

   let env = jvm::env()?;
   unsafe {
      if jni!(env, PushLocalFrame, 8) != 0 {
         jvm::clear_exception(env);
         return None;
      }
      let mode = (|| {
         let app = crate::install::application(env).ok()?;
         let get = jvm::method(
            env,
            jni!(env, GetObjectClass, app),
            c"getResources",
            signature!(() -> RESOURCES),
         )
         .ok()?;
         let resources = jni!(env, CallObjectMethodA, app, get, ptr::null());
         if jvm::clear_exception(env) || resources.is_null() {
            return None;
         }
         let get = jvm::method(
            env,
            jni!(env, GetObjectClass, resources),
            c"getConfiguration",
            signature!(() -> CONFIGURATION),
         )
         .ok()?;
         let configuration = jni!(env, CallObjectMethodA, resources, get, ptr::null());
         if jvm::clear_exception(env) || configuration.is_null() {
            return None;
         }
         let field = jni!(
            env,
            GetFieldID,
            jni!(env, GetObjectClass, configuration),
            c"uiMode".as_ptr(),
            c"I".as_ptr()
         );
         if field.is_null() {
            jvm::clear_exception(env);
            return None;
         }
         Some(jni!(env, GetIntField, configuration, field))
      })();
      jni!(env, PopLocalFrame, ptr::null_mut());
      mode.map(|mode| mode & NIGHT_MASK == NIGHT_YES)
   }
}

fn wake_at(at: Instant) {
   static TIMER: OnceLock<Option<mpsc::Sender<Instant>>> = OnceLock::new();
   let timer = TIMER.get_or_init(|| {
      let (send, deadlines) = mpsc::channel::<Instant>();
      let spawned = thread::Builder::new()
         .name("theme-timer".to_owned())
         .spawn(move || {
            let mut due: Option<Instant> = None;
            loop {
               let next = match due {
                  None => deadlines.recv().ok(),
                  Some(at) => {
                     match deadlines.recv_timeout(at.saturating_duration_since(Instant::now())) {
                        Ok(next) => Some(next),
                        Err(RecvTimeoutError::Timeout) => {
                           due = None;
                           crate::bridge::wake();
                           continue;
                        },
                        Err(RecvTimeoutError::Disconnected) => None,
                     }
                  },
               };
               let Some(next) = next else {
                  return;
               };
               due = Some(due.map_or(next, |due| due.min(next)));
            }
         });
      spawned.ok().map(|_| send)
   });
   if let Some(timer) = timer {
      let _ = timer.send(at);
   }
}

pub fn look_again() {
   BUSY.store(true, Ordering::Release);
}

pub fn base() -> Option<Base> {
   Base::ALL
      .get(usize::from(BASE.load(Ordering::Acquire)))
      .copied()
}

#[cfg(target_os = "ios")]
pub fn restarted() {
   live().pending = false;
}

pub fn needs_restart() -> bool {
   live().pending
}
