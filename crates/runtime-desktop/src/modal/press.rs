use std::{
   ffi::c_void,
   ptr,
   sync::{
      OnceLock,
      atomic::{
         AtomicUsize,
         Ordering,
      },
   },
};

#[cfg(arm64_desktop)] use phoenix_sigs::locate::modal;
use phoenix_sigs::locate::{
   modal::CloseWay,
   scroll::{
      Listeners,
      PushToVec,
   },
};

use crate::{
   border_scroll::hitbox_bounds,
   detour::{
      function_at,
      guarded,
   },
   gpui::{
      self,
      BareBox,
      ClosureTable,
   },
   host::Parts,
};

type IsHovered = unsafe extern "C" fn(*const c_void, *const c_void) -> bool;
type Grow = unsafe extern "C" fn(*mut c_void);
type AddListener = unsafe extern "C" fn(*mut c_void, *mut u8, *const ClosureTable);

pub const BUBBLING: u8 = 0;
pub const CAPTURING: u8 = 1;

static MOUSE: OnceLock<CloseWay> = OnceLock::new();
static BLOCKING: AtomicUsize = AtomicUsize::new(0);

pub(super) fn found_mouse(found: CloseWay) {
   MOUSE.get_or_init(|| found);
}

#[cfg(arm64_desktop)]
pub(super) fn find_mouse_alone(ix: &crate::located::LazyMap<'_>) {
   let Some(layout) = gpui::layout() else {
      return;
   };
   match crate::located::get("modal::dismiss", || modal::dismiss(ix, &layout.div)) {
      Ok(found) => {
         log::info!("mouse clicks: found {found:x?}");
         found_mouse(found);
      },
      Err(err) => log::warn!("mouse presses: {err}, double taps on rows don't work"),
   }
}

pub(super) fn found_blocking(offset: usize, room: usize) {
   if (1..room).contains(&offset) {
      BLOCKING.store(offset, Ordering::Release);
      log::info!("desktop modal: dialogs block the mouse (+{offset:#x})");
   } else {
      log::warn!(
         "desktop modal: mouse blocking +{offset:#x} lies outside Interactivity, dialogs let the \
          mouse through"
      );
   }
}

pub fn hovered(hit_area: *const c_void, window: *const c_void) -> bool {
   MOUSE.get().is_some_and(|mouse| {
      let is_hovered: IsHovered = function_at(mouse.hovered);
      unsafe { is_hovered(hit_area, window) }
   })
}

pub unsafe fn stop_propagation(app: *mut u8) -> bool {
   let mouse = MOUSE.get().filter(|_| !app.is_null());
   if let Some(mouse) = mouse {
      unsafe { app.add(mouse.lets_through).write(0) };
   }
   mouse.is_some()
}

#[cfg(x86_desktop)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseButton {
   Left,
   Right,
   Other,
}

#[cfg(x86_desktop)]
pub unsafe fn mouse_button(event: *const c_void) -> Option<MouseButton> {
   const LEFT: u8 = 2;
   const RIGHT: u8 = 3;
   let mouse = MOUSE.get().filter(|_| !event.is_null())?;
   let button = match unsafe { event.cast::<u8>().add(mouse.button).read() } {
      LEFT => MouseButton::Left,
      RIGHT => MouseButton::Right,
      _ => MouseButton::Other,
   };
   Some(button)
}

#[expect(
   clippy::needless_pass_by_ref_mut,
   reason = "callers write through the pointer"
)]
pub fn interactivity(div: &mut BareBox) -> Option<*mut u8> {
   let layout = MOUSE.get().and_then(|_| gpui::layout())?;
   let held = div.pointer(layout.div.interactivity.at);
   (!held.is_null()).then_some(held)
}

pub(super) unsafe fn push_growing<T>(list: *mut c_void, grow: usize, value: T) {
   let place = list.cast::<u8>();
   unsafe {
      let held = Parts::at(place);
      if held.len == held.cap {
         function_at::<Grow>(grow)(list);
      }
      let held = Parts::at(place);
      held.start().cast::<T>().add(held.len).write(value);
      let longer = Parts {
         len: held.len + 1,
         ..held
      };
      longer.write(place);
   }
}

pub unsafe fn append_listener(
   heard: &Listeners,
   interactivity: *mut u8,
   data: *mut u8,
   table: &'static ClosureTable,
) {
   let table = ptr::from_ref(table);
   unsafe {
      let held = interactivity.byte_add(heard.at).cast();
      match heard.push {
         PushToVec::Call(push) => function_at::<AddListener>(push)(held, data, table),
         PushToVec::Grow(grow) => push_growing(held, grow, (data, table)),
      }
   }
}

pub unsafe fn is_left(event: *const u8) -> bool {
   const BUTTON: usize = 0x10;
   const LEFT: u8 = 2;

   unsafe { event.add(BUTTON).read() == LEFT }
}

pub fn on_mouse_press(div: &mut BareBox, data: *mut u8, table: &'static ClosureTable) -> bool {
   let place = MOUSE.get().zip(interactivity(div));
   if let Some((mouse, held)) = place {
      unsafe { append_listener(&mouse.listeners, held, data, table) };
   }
   place.is_some()
}

pub(super) fn listen(div: &mut BareBox, table: &'static ClosureTable) -> bool {
   on_mouse_press(div, ptr::dangling_mut(), table)
}

pub fn block_mouse(div: &mut BareBox) -> bool {
   const BLOCK: u8 = 1;
   let offset = BLOCKING.load(Ordering::Acquire);
   let held = interactivity(div).filter(|_| offset > 0);
   if let Some(held) = held {
      unsafe { held.add(offset).write(BLOCK) };
   }
   held.is_some()
}

pub(super) struct Press {
   pub(super) data:     *const u8,
   #[cfg_attr(
      not(x86_desktop),
      expect(dead_code, reason = "only x86 knows the button")
   )]
   pub(super) event:    *const c_void,
   pub(super) phase:    u8,
   pub(super) hit_area: *const c_void,
   pub(super) window:   *const c_void,
   pub(super) app:      *mut u8,
}

impl Press {
   pub(super) fn is_hit(&self) -> bool {
      self.phase == BUBBLING && hovered(self.hit_area, self.window)
   }

   pub(super) fn bounds(&self) -> Option<[f32; 4]> {
      unsafe { hitbox_bounds(self.hit_area.cast()) }
   }

   pub(super) fn stop(&self) -> bool {
      unsafe { stop_propagation(self.app) }
   }

   #[cfg(x86_desktop)]
   fn is_with(&self, button: MouseButton) -> bool {
      unsafe { mouse_button(self.event) == Some(button) }
   }

   #[cfg(x86_desktop)]
   pub(super) fn is_left(&self) -> bool {
      self.is_with(MouseButton::Left)
   }

   #[cfg(not(x86_desktop))]
   pub(super) const fn is_left(&self) -> bool {
      true
   }

   #[cfg(x86_desktop)]
   pub(super) fn right_at(&self) -> Option<[f32; 2]> {
      const BEFORE_BUTTON: [usize; 2] = [16, 8];
      const INWARDS: f32 = 24.0;
      if !self.is_with(MouseButton::Right) {
         return None;
      }
      let [left, top, wide, tall] = self.bounds()?;
      let button = MOUSE.get()?.button;
      let places = BEFORE_BUTTON.map(|back| button.checked_sub(back));
      let mut points = places.into_iter().flatten().map(|at| {
         let event = self.event.cast::<u8>();
         unsafe { event.add(at).cast::<[f32; 2]>().read_unaligned() }
      });
      let is_inside =
         |[x, y]: &[f32; 2]| (left..=left + wide).contains(x) && (top..=top + tall).contains(y);
      points
         .find(is_inside)
         .or(Some([left + INWARDS, top + tall]))
   }

   #[cfg(not(x86_desktop))]
   pub(super) const fn right_at(&self) -> Option<[f32; 2]> {
      None
   }
}

pub(super) trait Hears {
   fn hear(press: &Press);
}

pub(super) const fn listener<T: Hears>() -> ClosureTable {
   ClosureTable::zst(heard::<T> as *const c_void)
}

unsafe fn heard<T: Hears>(
   data: *const u8,
   event: *const c_void,
   phase: u8,
   hit_area: *const c_void,
   window: *const c_void,
   app: *mut u8,
) {
   guarded(|| {
      T::hear(&Press {
         data,
         event,
         phase,
         hit_area,
         window,
         app,
      });
   });
}

struct Swallow;

impl Hears for Swallow {
   fn hear(press: &Press) {
      if press.is_hit() {
         press.stop();
      }
   }
}

pub fn eat_presses(div: &mut BareBox) -> bool {
   static SWALLOW: ClosureTable = listener::<Swallow>();
   listen(div, &SWALLOW)
}

#[cfg(test)]
mod tests {
   use super::*;

   unsafe extern "C" fn grown(list: *mut c_void) {
      unsafe {
         let place = list.cast::<u8>();
         let held = Parts::at(place);
         let mut room = Vec::<u64>::with_capacity(held.cap + 4);
         ptr::copy_nonoverlapping(held.start().cast(), room.as_mut_ptr(), held.len);
         let (cap, start) = (room.capacity(), room.leak().as_mut_ptr());
         let moved = Parts {
            cap,
            ptr: start.expose_provenance(),
            len: held.len,
         };
         moved.write(place);
      }
   }

   #[test]
   fn a_full_list_grows_before_it_is_written() {
      let mut list = Parts::empty(8);
      let place = (&raw mut list).cast();
      let grow = crate::detour::address_of(grown as Grow);
      for value in 1..=6_u64 {
         unsafe { push_growing(place, grow, value) };
      }
      assert_eq!(list.len, 6);
      let values = unsafe { std::slice::from_raw_parts(list.start().cast::<u64>(), 6) };
      assert_eq!(values, [1, 2, 3, 4, 5, 6]);
   }

   #[test]
   fn without_the_mouse_nothing_is_heard() {
      let mut div = BareBox::zeroed();
      assert!(!eat_presses(&mut div) && !block_mouse(&mut div));
      assert!(!hovered(ptr::null(), ptr::null()));
      assert!(!unsafe { stop_propagation(ptr::null_mut()) });
   }
}
