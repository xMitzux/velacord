use std::{
   ffi::c_void,
   ptr,
   sync::{
      Arc,
      Mutex,
   },
};

use super::raw::{
   ClosureTable,
   TextRef,
};
use crate::{
   detour::guarded,
   modal,
   settings,
   switches::locked,
};

#[derive(Clone, Copy)]
pub struct Click {
   pub window: *mut c_void,
   pub app:    *mut c_void,
}

pub type CalledOnClick = Arc<dyn Fn(Click) + Send + Sync>;
pub type OnTurn = Arc<dyn Fn(bool) + Send + Sync>;

pub(super) fn click(run: impl Fn() + Send + Sync + 'static) -> CalledOnClick {
   Arc::new(move |_| run())
}

pub(super) fn click_apart(run: impl Fn() + Clone + Send + Sync + 'static) -> CalledOnClick {
   click(move || {
      std::thread::spawn(run.clone());
   })
}

#[derive(Clone)]
pub(super) enum Action {
   Click(CalledOnClick),
   Turn(OnTurn),
   Choose(Arc<[CalledOnClick]>),
}

pub struct Kept<T>(Mutex<Vec<T>>);

impl<T: Clone> Kept<T> {
   pub const fn nothing() -> Self {
      Self(Mutex::new(Vec::new()))
   }

   pub fn forget_all(&self) {
      locked(&self.0).clear();
   }

   pub fn keep(&self, value: T) -> u64 {
      let mut values = locked(&self.0);
      values.push(value);
      values.len() as u64
   }

   pub fn numbered(&self, number: u64) -> Option<T> {
      let at = usize::try_from(number).ok()?.checked_sub(1)?;
      locked(&self.0).get(at).cloned()
   }

   pub unsafe fn held(&self, place: *const u64) -> Option<T> {
      let number = unsafe { place.as_ref() }?;
      self.numbered(*number)
   }
}

pub(super) static ACTIONS: Kept<Action> = Kept::nothing();

pub(super) static CLICKED: ClosureTable = ClosureTable::for_u64(clicked as *const c_void);
pub(super) static TURNED: ClosureTable = ClosureTable::for_u64(turned as *const c_void);
pub(super) static CHOSEN: ClosureTable = ClosureTable::for_u64(chosen as *const c_void);
static PRESSED: ClosureTable = ClosureTable::zst(pressed as *const c_void);

unsafe extern "C" fn clicked(
   held: *const u64,
   _event: *const c_void,
   window: *mut c_void,
   app: *mut c_void,
) {
   guarded(|| {
      if let Some(Action::Click(run)) = unsafe { ACTIONS.held(held) } {
         run(Click { window, app });
      }
   });
}

unsafe fn turned(held: *const u64, on: u8, _window: *mut c_void, _app: *mut c_void) {
   guarded(|| {
      if let Some(Action::Turn(run)) = unsafe { ACTIONS.held(held) } {
         run(on != 0);
      }
   });
}

unsafe fn chosen(held: *const u64, value: *const TextRef, window: *mut c_void, app: *mut c_void) {
   guarded(|| {
      let value = unsafe { value.as_ref().and_then(|value| value.text()) };
      let at = value.and_then(|value| value.parse::<usize>().ok());
      if let (Some(at), Some(Action::Choose(options))) = (at, unsafe { ACTIONS.held(held) })
         && let Some(run) = options.get(at)
      {
         run(Click { window, app });
      }
   });
}

unsafe fn pressed(
   number: *const u8,
   _event: *mut u8,
   phase: u8,
   hit_area: *const c_void,
   window: *const c_void,
   app: *mut u8,
) {
   guarded(|| {
      if phase == modal::BUBBLING
         && modal::hovered(hit_area, window)
         && let Some(Action::Click(run)) = ACTIONS.numbered(number.addr() as u64)
      {
         run(Click {
            window: window.cast_mut(),
            app:    app.cast(),
         });
         settings::refresh();
      }
   });
}

impl super::raw::BareBox {
   pub(super) fn clickable(mut self, run: CalledOnClick) -> Self {
      super::div::pointing(&mut self);
      let number = usize::try_from(ACTIONS.keep(Action::Click(run))).unwrap_or(0);
      modal::on_mouse_press(&mut self, ptr::without_provenance_mut(number), &PRESSED);
      self
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn what_is_kept_is_numbered_from_one() {
      let kept = Kept::nothing();
      assert_eq!([kept.keep('a'), kept.keep('b')], [1, 2]);
      let found = [0, 1, 2, 3, u64::MAX].map(|number| kept.numbered(number));
      assert_eq!(found, [None, Some('a'), Some('b'), None, None]);
      assert_eq!(unsafe { kept.held(&2) }, Some('b'));
      assert_eq!(unsafe { kept.held(ptr::null()) }, None);
      kept.forget_all();
      assert_eq!(kept.numbered(1), None);
   }
}
