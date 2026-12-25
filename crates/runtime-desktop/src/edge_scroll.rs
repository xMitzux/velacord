use std::{
   collections::HashMap,
   ffi::c_void,
   sync::{
      LazyLock,
      Mutex,
      OnceLock,
      PoisonError,
      atomic::{
         AtomicBool,
         AtomicU32,
         AtomicU64,
         Ordering,
      },
   },
   time::Instant,
};

use phoenix_sigs::locate::scroll::{
   MouseMove,
   ScrollHandle,
};

use crate::{
   gpui::{
      RawDiv,
      RcFnVtbl,
   },
   os::{
      DesktopOs,
      Os,
   },
};

type ScrollNewFn = unsafe extern "C" fn() -> usize;
type SetOffsetFn = unsafe extern "C" fn(*const usize, f32, f32);

#[derive(Clone, Copy)]
struct Edges {
   handle: ScrollHandle,
   moves:  MouseMove,
   left:   u8,
}

static EDGES: OnceLock<Edges> = OnceLock::new();

pub fn install(ix: &crate::located::LazyIndex<'_>) {
   let handle = crate::located::get("scroll::scroll_handle", || {
      phoenix_sigs::locate::scroll::scroll_handle(ix)
   });
   let moves = crate::located::get("scroll::mouse_move", || {
      phoenix_sigs::locate::scroll::mouse_move(ix)
   });
   match (handle, moves) {
      (Ok(handle), Ok(moves)) => {
         if let Some(left) = moves.left {
            let _ = EDGES.set(Edges {
               handle,
               moves,
               left,
            });
         } else {
            log::warn!("edge scroll: the left button's value did not decode, drags don't scroll");
         }
      },
      (Err(err), _) | (_, Err(err)) => log::warn!("edge scroll: {err}, drags don't scroll"),
   }
}

const EDGE: f32 = 24.0;
const SLOWEST: f32 = 400.0;
const PER_PIXEL: f32 = 40.0;
const FASTEST: f32 = 4000.0;
const LONGEST_STEP_MS: u64 = 50;

static START: LazyLock<Instant> = LazyLock::new(Instant::now);

fn now_ms() -> u64 {
   u64::try_from(START.elapsed().as_millis()).unwrap_or(u64::MAX)
}

struct Edge {
   handle:  usize,
   page:    AtomicU64,
   dragged: AtomicBool,
   speed:   AtomicU32,
   stepped: AtomicU64,
}

static BOXES: LazyLock<Mutex<HashMap<String, &'static Edge>>> =
   LazyLock::new(|| Mutex::new(HashMap::new()));

static MOVE_VTBL: RcFnVtbl = RcFnVtbl {
   drop_in_place: noop_drop as *const c_void,
   size:          0,
   align:         1,
   call_once:     on_move as *const c_void,
   call_mut:      on_move as *const c_void,
   call:          on_move as *const c_void,
   extra:         std::ptr::null(),
};

const unsafe extern "C" fn noop_drop(_data: *mut u8) {}

pub fn attach(div: &mut RawDiv, id: &str, page: u64) {
   let Some(edges) = EDGES.get() else {
      return;
   };
   let Some(interactivity) = crate::modal::interactivity(div) else {
      return;
   };
   let layout = edges.handle;
   let edge = *BOXES
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .entry(id.to_owned())
      .or_insert_with(|| {
         let handle = unsafe { std::mem::transmute::<usize, ScrollNewFn>(layout.new)() };
         Box::leak(Box::new(Edge {
            handle,
            page: AtomicU64::new(page),
            dragged: AtomicBool::new(false),
            speed: AtomicU32::new(0),
            stepped: AtomicU64::new(0),
         }))
      });
   let set_offset = |x: f32, y: f32| unsafe {
      std::mem::transmute::<usize, SetOffsetFn>(layout.set_offset)(&raw const edge.handle, x, y);
   };
   if edge.page.swap(page, Ordering::Relaxed) != page {
      edge.speed.store(0, Ordering::Relaxed);
      set_offset(0.0, 0.0);
   }
   if Os::primary_held() == Some(false) {
      edge.dragged.store(false, Ordering::Relaxed);
      edge.speed.store(0, Ordering::Relaxed);
   }
   let speed = f32::from_bits(edge.speed.load(Ordering::Relaxed));
   let now = now_ms();
   let elapsed = now.saturating_sub(edge.stepped.swap(now, Ordering::Relaxed));
   if speed != 0.0 {
      let point = unsafe {
         let handle = std::ptr::with_exposed_provenance::<u8>(edge.handle);
         let cell = handle
            .add(layout.offset)
            .cast::<*const u8>()
            .read_unaligned();
         let free = cell.add(layout.borrow).cast::<isize>().read_unaligned() == 0;
         let max = handle.add(layout.max_offset).cast::<f32>().read_unaligned();
         free.then(|| {
            (
               cell.add(layout.point).cast::<[f32; 2]>().read_unaligned(),
               max,
            )
         })
      };
      if let Some(([x, y], max)) = point {
         #[expect(clippy::cast_precision_loss, reason = "at most LONGEST_STEP_MS")]
         let seconds = elapsed.min(LONGEST_STEP_MS) as f32 / 1000.0;
         let next = speed.mul_add(-seconds, x).clamp(-max.max(0.0), 0.0);
         if (next - x).abs() < f32::EPSILON && seconds > 0.0 {
            edge.speed.store(0, Ordering::Relaxed);
         } else {
            set_offset(next, y);
            crate::modal::refresh_overlays();
         }
      }
   }
   unsafe {
      let strong = std::ptr::with_exposed_provenance_mut::<usize>(edge.handle);
      strong.write(strong.read() + 1);
      interactivity
         .add(layout.tracked)
         .cast::<usize>()
         .write_unaligned(edge.handle);
      crate::modal::push_listener(
         edges.moves.push,
         interactivity.add(edges.moves.listeners).cast::<c_void>(),
         std::ptr::from_ref(edge).cast_mut().cast::<u8>(),
         &MOVE_VTBL,
      );
   }
}

pub fn listen_moves(div: &mut RawDiv, data: *mut u8, vtbl: &'static RcFnVtbl) -> bool {
   let (Some(edges), Some(interactivity)) = (EDGES.get(), crate::modal::interactivity(div)) else {
      return false;
   };
   unsafe {
      crate::modal::push_listener(
         edges.moves.push,
         interactivity.add(edges.moves.listeners).cast::<c_void>(),
         data,
         vtbl,
      );
   }
   true
}

pub fn knows_bounds() -> bool {
   EDGES.get().is_some()
}

pub unsafe fn hitbox_bounds(hitbox: *const u8) -> Option<[f32; 4]> {
   let edges = EDGES.get()?;
   if hitbox.is_null() {
      return None;
   }
   Some(unsafe {
      hitbox
         .add(edges.moves.hitbox_bounds)
         .cast::<[f32; 4]>()
         .read_unaligned()
   })
}

pub unsafe fn moved(event: *const u8) -> Option<([f32; 2], bool)> {
   let edges = EDGES.get()?;
   if event.is_null() {
      return None;
   }
   unsafe {
      Some((
         event
            .add(edges.moves.position)
            .cast::<[f32; 2]>()
            .read_unaligned(),
         event.add(edges.moves.pressed_button).read() == edges.left,
      ))
   }
}

unsafe fn on_move(
   data: *const Edge,
   event: *const u8,
   phase: u8,
   hitbox: *const u8,
   window: *const c_void,
   app: *mut u8,
) {
   let _ = std::panic::catch_unwind(|| {
      let Some(edges) = EDGES.get().filter(|_| phase == crate::modal::PHASE_CAPTURE) else {
         return;
      };
      let moves = edges.moves;
      let (edge, [x, y], held, [left, top, width, height]) = unsafe {
         (
            &*data,
            event
               .add(moves.position)
               .cast::<[f32; 2]>()
               .read_unaligned(),
            event.add(moves.pressed_button).read() == edges.left,
            hitbox
               .add(moves.hitbox_bounds)
               .cast::<[f32; 4]>()
               .read_unaligned(),
         )
      };
      if !held || Os::primary_held() == Some(false) {
         edge.dragged.store(false, Ordering::Relaxed);
         edge.speed.store(0, Ordering::Relaxed);
         return;
      }
      if !edge.dragged.load(Ordering::Relaxed) {
         let inside = (left..=left + width).contains(&x) && (top..=top + height).contains(&y);
         if !inside {
            return;
         }
         edge.dragged.store(true, Ordering::Relaxed);
      }
      let past = if x > left + width - EDGE {
         x - (left + width - EDGE)
      } else if x < left + EDGE {
         x - (left + EDGE)
      } else {
         0.0
      };
      let speed = if past == 0.0 {
         0.0
      } else {
         past
            .abs()
            .mul_add(PER_PIXEL, SLOWEST)
            .min(FASTEST)
            .copysign(past)
      };
      let was = f32::from_bits(edge.speed.swap(speed.to_bits(), Ordering::Relaxed));
      if was == 0.0 && speed != 0.0 {
         edge.stepped.store(now_ms(), Ordering::Relaxed);
         #[cfg(any(x86_desktop, target_os = "macos"))]
         {
            let window = window.cast_mut();
            let requested = unsafe {
               crate::redraw::read_current_view(window).is_some()
                  && crate::modal::request_animation_frame(window, app.cast())
            };
            if requested {
               return;
            }
         }
         #[cfg(not(any(x86_desktop, target_os = "macos")))]
         let _ = (window, app);
         crate::modal::refresh_overlays();
      }
   });
}
