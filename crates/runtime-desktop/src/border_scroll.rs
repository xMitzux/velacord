use std::{
   collections::HashMap,
   ffi::c_void,
   panic,
   ptr,
   sync::{
      LazyLock,
      Mutex,
      MutexGuard,
      OnceLock,
      PoisonError,
   },
   time::{
      Duration,
      Instant,
   },
};

use phoenix_sigs::locate::scroll::{
   self,
   HandleOfScroll,
   MoveOfMouse,
};

use crate::{
   detour::function_at,
   gpui::{
      BareBox,
      ClosureTable,
   },
   located::{
      self,
      LazyMap,
   },
   modal,
   os,
};

type NewCall = unsafe extern "C" fn() -> usize;
type MoveToCall = unsafe extern "C" fn(*const usize, f32, f32);

struct Found {
   scroll: HandleOfScroll,
   mouse:  MoveOfMouse,
   left:   u8,
}

static FOUND: OnceLock<Found> = OnceLock::new();
static BOXES: LazyLock<Mutex<HashMap<String, &'static ScrollBox>>> = LazyLock::new(Mutex::default);
static DRAGGED: ClosureTable = ClosureTable::zst(dragged as *const c_void);

pub fn install(ix: &LazyMap<'_>) {
   let scroll = located::get("scroll::handle_of_scroll", || scroll::handle_of_scroll(ix));
   let mouse = located::get("scroll::move_of_mouse", || scroll::move_of_mouse(ix));
   let found = scroll.and_then(|scroll| {
      let mouse = mouse?;
      let left = mouse
         .held
         .value
         .ok_or("no value was read for the left mouse button")?;
      Ok(Found {
         scroll,
         mouse,
         left,
      })
   });
   match found {
      Ok(found) => {
         FOUND.get_or_init(|| found);
      },
      Err(err) => log::warn!("edge scroll: {err}, dragging doesn't move the list"),
   }
}

struct Motion {
   page:     u64,
   dragging: bool,
   speed:    f32,
   since:    Instant,
}

impl Motion {
   const STEP_LIMIT: Duration = Duration::from_millis(50);

   const fn stop(&mut self) {
      self.dragging = false;
      self.speed = 0.0;
   }

   fn step(&mut self, now: Instant, x: f32, room: f32) -> Option<f32> {
      let passed = now
         .saturating_duration_since(self.since)
         .min(Self::STEP_LIMIT);
      self.since = now;
      if self.speed == 0.0 {
         return None;
      }
      let first = -room.max(0.0);
      let end = if self.speed > 0.0 { first } else { 0.0 };
      if (x - end).abs() < f32::EPSILON {
         self.speed = 0.0;
         return None;
      }
      Some(
         self
            .speed
            .mul_add(-passed.as_secs_f32(), x)
            .clamp(first, 0.0),
      )
   }

   fn drag(
      &mut self,
      now: Instant,
      [x, y]: [f32; 2],
      [left, top, width, height]: [f32; 4],
   ) -> bool {
      let inside = (left..=left + width).contains(&x) && (top..=top + height).contains(&y);
      self.dragging |= inside;
      if !self.dragging {
         return false;
      }
      let rested = self.speed == 0.0;
      self.speed = speed(x, left, left + width);
      let starts = rested && self.speed != 0.0;
      if starts {
         self.since = now;
      }
      starts
   }
}

fn speed(x: f32, left: f32, right: f32) -> f32 {
   const EDGE: f32 = 24.0;
   const SLOWEST: f32 = 400.0;
   const FASTEST: f32 = 4000.0;
   const SPEED_PER_PIXEL: f32 = 40.0;
   let past = (x - right + EDGE).max(0.0);
   let past = if past > 0.0 {
      past
   } else {
      (x - left - EDGE).min(0.0)
   };
   if past == 0.0 {
      return 0.0;
   }
   past
      .abs()
      .mul_add(SPEED_PER_PIXEL, SLOWEST)
      .min(FASTEST)
      .copysign(past)
}

struct ScrollBox {
   handle: usize,
   motion: Mutex<Motion>,
}

impl ScrollBox {
   fn new(layout: &HandleOfScroll, page: u64) -> &'static Self {
      let new = function_at::<NewCall>(layout.make);
      Box::leak(Box::new(Self {
         handle: unsafe { new() },
         motion: Mutex::new(Motion {
            page,
            dragging: false,
            speed: 0.0,
            since: Instant::now(),
         }),
      }))
   }

   fn motion(&self) -> MutexGuard<'_, Motion> {
      self.motion.lock().unwrap_or_else(PoisonError::into_inner)
   }

   const fn memory(&self) -> *mut u8 {
      ptr::with_exposed_provenance_mut(self.handle)
   }

   unsafe fn place(&self, layout: &HandleOfScroll) -> Option<([f32; 2], f32)> {
      unsafe {
         let room = self
            .memory()
            .byte_add(layout.most)
            .cast::<f32>()
            .read_unaligned();
         let cell = self
            .memory()
            .byte_add(layout.cell.at)
            .cast::<*const u8>()
            .read_unaligned();
         let borrowed = cell
            .byte_add(layout.cell.borrow)
            .cast::<isize>()
            .read_unaligned();
         let at = cell.byte_add(layout.cell.point).cast::<[f32; 2]>();
         (borrowed == 0).then(|| (at.read_unaligned(), room))
      }
   }

   unsafe fn move_to(&self, layout: &HandleOfScroll, [x, y]: [f32; 2]) {
      let move_to = function_at::<MoveToCall>(layout.go);
      unsafe { move_to(&raw const self.handle, x, y) }
   }

   const unsafe fn share(&self) -> usize {
      let owners = self.memory().cast::<usize>();
      unsafe { owners.write(owners.read() + 1) };
      self.handle
   }
}

pub fn attach(div: &mut BareBox, id: &str, page: u64) {
   let (Some(found), Some(target)) = (FOUND.get(), modal::interactivity(div)) else {
      return;
   };
   let layout = &found.scroll;
   let this = *BOXES
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .entry(id.to_owned())
      .or_insert_with(|| ScrollBox::new(layout, page));
   let (turned, moved_to) = {
      let mut motion = this.motion();
      let turned = motion.page != page;
      if turned {
         motion.page = page;
         motion.speed = 0.0;
      }
      if os::is_primary_down() == Some(false) {
         motion.stop();
      }
      let now = Instant::now();
      let place = if motion.speed == 0.0 {
         None
      } else {
         unsafe { this.place(layout) }
      };
      let moved_to = place.and_then(|([x, y], room)| Some([motion.step(now, x, room)?, y]));
      motion.since = now;
      (turned, moved_to)
   };
   unsafe {
      if let Some(point) = moved_to.or_else(|| turned.then_some([0.0; 2])) {
         this.move_to(layout, point);
      }
      if moved_to.is_some() {
         modal::redraw_overlays();
      }
      target
         .byte_add(layout.tracked)
         .cast::<usize>()
         .write_unaligned(this.share());
      let held = ptr::from_ref(this).cast_mut().cast();
      modal::append_listener(&found.mouse.listeners, target, held, &DRAGGED);
   }
}

pub fn listen_moves(div: &mut BareBox, data: *mut u8, own: &'static ClosureTable) -> bool {
   let place = FOUND.get().zip(modal::interactivity(div));
   if let Some((found, target)) = place {
      unsafe { modal::append_listener(&found.mouse.listeners, target, data, own) };
   }
   place.is_some()
}

pub fn knows_bounds() -> bool {
   FOUND.get().is_some()
}

pub unsafe fn hitbox_bounds(hit_area: *const u8) -> Option<[f32; 4]> {
   let at = FOUND.get().filter(|_| !hit_area.is_null())?.mouse.bounds;
   Some(unsafe { hit_area.byte_add(at).cast::<[f32; 4]>().read_unaligned() })
}

pub unsafe fn moved(event: *const u8) -> Option<([f32; 2], bool)> {
   let found = FOUND.get().filter(|_| !event.is_null())?;
   unsafe {
      let point = event
         .byte_add(found.mouse.point)
         .cast::<[f32; 2]>()
         .read_unaligned();
      let button = event.byte_add(found.mouse.held.at).read();
      Some((point, button == found.left))
   }
}

unsafe fn dragged(
   this: *const ScrollBox,
   event: *const u8,
   phase: u8,
   hit_area: *const u8,
   window: *mut c_void,
   app: *mut c_void,
) {
   if phase != modal::CAPTURING {
      return;
   }
   let handled = panic::catch_unwind(|| unsafe {
      let (Some((point, held)), Some(bounds)) = (moved(event), hitbox_bounds(hit_area)) else {
         return;
      };
      let starts = {
         let mut motion = (*this).motion();
         if held && os::is_primary_down() != Some(false) {
            motion.drag(Instant::now(), point, bounds)
         } else {
            motion.stop();
            false
         }
      };
      if starts && !next_frame(window, app) {
         modal::redraw_overlays();
      }
   });
   if handled.is_err() {
      log::error!("edge scroll: following the mouse failed");
   }
}

#[cfg(any(x86_desktop, target_os = "macos"))]
unsafe fn next_frame(window: *mut c_void, app: *mut c_void) -> bool {
   unsafe {
      crate::redraw::view_on_screen(window).is_some() && modal::request_animation_frame(window, app)
   }
}

#[cfg(not(any(x86_desktop, target_os = "macos")))]
const unsafe fn next_frame(_window: *mut c_void, _app: *mut c_void) -> bool {
   false
}

#[cfg(test)]
mod tests {
   use super::*;

   const BOUNDS: [f32; 4] = [100.0, 0.0, 200.0, 50.0];

   fn resting(since: Instant) -> Motion {
      Motion {
         page: 0,
         dragging: false,
         speed: 0.0,
         since,
      }
   }

   fn close(left: Option<f32>, right: f32) -> bool {
      left.is_some_and(|left| (left - right).abs() < 0.01)
   }

   #[test]
   fn the_closer_to_the_edge_the_faster() {
      assert!(speed(200.0, 100.0, 300.0) == 0.0);
      assert!((speed(286.0, 100.0, 300.0) - 800.0).abs() < 0.01);
      assert!((speed(114.0, 100.0, 300.0) + 800.0).abs() < 0.01);
      assert!((speed(900.0, 100.0, 300.0) - 4000.0).abs() < 0.01);
   }

   #[test]
   fn a_drag_has_to_begin_inside() {
      let now = Instant::now();
      let mut motion = resting(now);
      assert!(!motion.drag(now, [400.0, 10.0], BOUNDS));
      assert!(!motion.drag(now, [200.0, 10.0], BOUNDS));
      assert!(motion.drag(now, [400.0, 90.0], BOUNDS));
      assert!(!motion.drag(now, [410.0, 90.0], BOUNDS));
      motion.stop();
      assert!(!motion.drag(now, [400.0, 90.0], BOUNDS));
   }

   #[test]
   fn a_step_is_short_and_stops_at_the_end() {
      let start = Instant::now();
      let mut motion = resting(start);
      motion.speed = 1000.0;
      let later = start + Duration::from_millis(20);
      assert!(close(motion.step(later, -10.0, 500.0), -30.0));
      let much_later = later + Duration::from_secs(5);
      assert!(close(motion.step(much_later, -10.0, 500.0), -60.0));
      assert!(close(
         motion.step(much_later + Duration::from_millis(50), -480.0, 500.0),
         -500.0
      ));
      assert_eq!(motion.step(much_later, -500.0, 500.0), None);
      assert!(motion.speed == 0.0);
      motion.speed = -1000.0;
      assert_eq!(motion.step(much_later, 0.0, 500.0), None);
   }
}
