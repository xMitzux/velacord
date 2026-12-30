use std::{
   ffi::c_void,
   sync::{
      OnceLock,
      mpsc::Sender,
   },
};

use crate::{
   detour::guarded,
   gpui::{
      BareBox,
      ClosureTable,
   },
   modal,
   soon::worker,
};

pub struct Presses {
   thread: &'static str,
   tell:   fn(u64),
   queue:  OnceLock<Option<Sender<u64>>>,
}

impl Presses {
   pub const fn new(thread: &'static str) -> Self {
      Self::telling(thread, phoenix_runtime::wasm_button_pressed)
   }

   const fn telling(thread: &'static str, tell: fn(u64)) -> Self {
      Self {
         thread,
         tell,
         queue: OnceLock::new(),
      }
   }

   pub fn send(&'static self, button: u64) -> bool {
      let queue = self.queue.get_or_init(|| worker(self.thread, self.tell));
      queue
         .as_ref()
         .is_some_and(|queue| queue.send(button).is_ok())
   }
}

pub trait WhenPressed {
   fn press(held: u64);
}

pub fn listen<P: WhenPressed>(div: &mut BareBox, held: u64) -> bool {
   let listener = const { &ClosureTable::zst(mouse_down::<P> as *const c_void) };
   modal::on_mouse_press(div, held as *mut u8, listener)
}

unsafe fn mouse_down<P: WhenPressed>(
   held: *const u8,
   _event: *mut u8,
   phase: u8,
   hit_area: *const c_void,
   window: *const c_void,
   _app: *mut u8,
) {
   let is_done = guarded(|| {
      if phase == modal::BUBBLING && modal::hovered(hit_area, window) {
         P::press(held as u64);
      }
   });
   if is_done.is_none() {
      log::error!("a mouse press panicked");
   }
}

#[cfg(test)]
mod tests {
   use std::{
      sync::Mutex,
      thread,
      time::{
         Duration,
         Instant,
      },
   };

   use super::*;
   use crate::switches::locked;

   #[test]
   fn presses_arrive_in_order_and_survive_a_panic() {
      static TOLD: Mutex<Vec<u64>> = Mutex::new(Vec::new());
      static PRESSES: Presses = Presses::telling("test-presses", |id| {
         assert_ne!(id, 2, "on purpose");
         locked(&TOLD).push(id);
      });

      assert!([1, 2, 3, 4].into_iter().all(|id| PRESSES.send(id)));
      let start = Instant::now();
      while locked(&TOLD).len() < 3 && start.elapsed() < Duration::from_secs(10) {
         thread::sleep(Duration::from_millis(1));
      }
      assert_eq!(*locked(&TOLD), [1, 3, 4]);
   }
}
