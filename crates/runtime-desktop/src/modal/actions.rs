use std::{
   ffi::c_void,
   ptr,
   sync::Arc,
};

use super::{
   list::ListRow,
   press::{
      Hears,
      Press,
      listen_mouse_down,
      listener,
   },
   spec::{
      OnPress,
      OnTurn,
   },
   stage,
   work::page_work,
};
use crate::{
   detour::guarded,
   gpui::{
      self,
      ClosureTable,
      Kept,
      RawDiv,
      TextRef,
      shared_str,
   },
};

#[derive(Clone)]
pub enum Action {
   Press(OnPress),
   Here(fn(*mut c_void)),
   Turn(OnTurn),
   Choose(Arc<[OnPress]>),
   Row(ListRow),
}

static ACTIONS: Kept<Action> = Kept::nothing();

impl Action {
   pub fn run(self, app: *mut c_void) {
      match self {
         Self::Press(run) => page_work(move || run()),
         Self::Here(run) => run(app),
         Self::Turn(_) | Self::Choose(_) | Self::Row(_) => {},
      }
   }

   pub fn close() -> Self {
      Self::Here(|_| stage::close_open())
   }

   pub fn keep(self) -> u64 {
      ACTIONS.keep(self)
   }
}

pub fn forget_all() {
   ACTIONS.forget_all();
}

pub static CLICKED: ClosureTable = ClosureTable::for_u64(clicked as *const c_void);
pub static TURNED: ClosureTable = ClosureTable::for_u64(turned as *const c_void);
pub static CHOSEN: ClosureTable = ClosureTable::for_u64(chosen as *const c_void);
pub static CLOSED: ClosureTable = ClosureTable::for_u64(closed as *const c_void);

unsafe extern "C" fn clicked(
   held: *const u64,
   _event: *const c_void,
   _window: *mut c_void,
   app: *mut c_void,
) {
   guarded(|| {
      let action = unsafe { ACTIONS.held(held) };
      if let Some(action) = action.filter(|_| stage::open_number().is_some()) {
         action.run(app);
      }
   });
}

unsafe fn turned(held: *const u64, on: u8, _window: *mut c_void, _app: *mut c_void) {
   guarded(|| {
      if let Some(Action::Turn(run)) = unsafe { ACTIONS.held(held) } {
         page_work(move || run(on != 0));
      }
   });
}

unsafe fn chosen(held: *const u64, value: *const TextRef, _window: *mut c_void, _app: *mut c_void) {
   guarded(|| {
      let (action, value) = unsafe { (ACTIONS.held(held), shared_str(value)) };
      let at = value.and_then(|value| value.parse::<usize>().ok());
      if let (Some(Action::Choose(options)), Some(at)) = (action, at)
         && let Some(run) = options.get(at).cloned()
      {
         page_work(move || run());
      }
   });
}

unsafe extern "C" fn closed(_held: *const u64, _window: *mut c_void, _app: *mut c_void) {
   guarded(stage::close_open);
}

pub fn numbered(press: &Press) -> Option<Action> {
   ACTIONS.numbered(press.data.addr() as u64)
}

pub fn listen(div: &mut RawDiv, action: Action, table: &'static ClosureTable) -> bool {
   let number = usize::try_from(action.keep()).unwrap_or(0);
   gpui::pointing(div);
   listen_mouse_down(div, ptr::without_provenance_mut(number), table)
}

struct Pressed;

impl Hears for Pressed {
   fn hear(press: &Press) {
      if press.is_hit()
         && stage::open_number().is_some()
         && let Some(Action::Press(run)) = numbered(press)
      {
         page_work(move || run());
      }
   }
}

pub fn pressable(div: &mut RawDiv, run: OnPress) -> bool {
   static PRESSED: ClosureTable = listener::<Pressed>();
   listen(div, Action::Press(run), &PRESSED)
}
