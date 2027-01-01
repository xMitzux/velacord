use std::{
   cell::{
      Cell,
      RefCell,
   },
   ptr::with_exposed_provenance_mut,
   sync::Once,
   time::{
      Duration,
      Instant,
   },
};

use crate::{
   glass::windows::is_page,
   os,
};

const LARGEST_WINDOW: usize = 0x4000;
const LOOK_AGAIN: Duration = Duration::from_secs(1);

#[derive(Clone, Copy)]
struct Known {
   renderer: usize,
   window:   Option<Held>,
   since:    Instant,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Held {
   window: usize,
   state:  usize,
}

thread_local! {
   static BESIDE: Cell<bool> = const { Cell::new(false) };
   static KNOWN: RefCell<Vec<Known>> = const { RefCell::new(Vec::new()) };
}

impl Held {
   fn is_still_there(&self) -> bool {
      os::state_of_window(with_exposed_provenance_mut(self.window)) == Some(self.state)
   }
}

impl Known {
   fn holds(&self) -> bool {
      match &self.window {
         Some(held) => held.is_still_there(),
         None => self.since.elapsed() < LOOK_AGAIN,
      }
   }
}

fn holder_of(renderer: usize, windows: &[Held]) -> Option<Held> {
   windows
      .iter()
      .copied()
      .filter(|held| (held.state..held.state + LARGEST_WINDOW).contains(&renderer))
      .max_by_key(|held| held.state)
}

fn find(renderer: usize) -> Option<Held> {
   static MISSED: Once = Once::new();
   let mut windows = Vec::new();
   os::each_window(|window| {
      if os::belongs_to_discord(window)
         && let Some(state) = os::state_of_window(window)
      {
         windows.push(Held {
            window: window.expose_provenance(),
            state,
         });
      }
   });
   let found = holder_of(renderer, &windows);
   if found.is_none() {
      MISSED.call_once(|| log::warn!("glass: the window of a picture is not known"));
   }
   found
}

fn window_of(renderer: usize) -> Option<Held> {
   KNOWN.with_borrow_mut(|known| {
      known.retain(Known::holds);
      if let Some(known) = known.iter().find(|known| known.renderer == renderer) {
         return known.window;
      }
      let window = find(renderer);
      known.push(Known {
         renderer,
         window,
         since: Instant::now(),
      });
      window
   })
}

pub fn look(renderer: usize) -> bool {
   let is_beside =
      window_of(renderer).is_some_and(|held| !is_page(with_exposed_provenance_mut(held.window)));
   BESIDE.set(is_beside);
   is_beside
}

pub fn is_now() -> bool {
   BESIDE.get()
}

pub fn over() {
   BESIDE.set(false);
}

#[cfg(test)]
mod tests {
   use super::{
      Held,
      LARGEST_WINDOW,
      holder_of,
   };

   #[test]
   fn a_picture_belongs_to_the_window_around_it() {
      let held = |window, state| Held { window, state };
      let page = held(1, 0x10_0000);
      let overlay = held(2, 0x10_2000);
      for windows in [[page, overlay], [overlay, page]] {
         assert_eq!(holder_of(0x10_02E0, &windows), Some(page));
         assert_eq!(holder_of(0x10_22E0, &windows), Some(overlay));
         assert_eq!(holder_of(0x0F_FFFF, &windows), None);
         assert_eq!(holder_of(0x10_2000 + LARGEST_WINDOW, &windows), None);
      }
   }
}
