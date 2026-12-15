use std::{
   cell::Cell,
   ffi::c_void,
   ptr,
   sync::{
      Arc,
      Mutex,
      OnceLock,
      PoisonError,
      atomic::{
         AtomicU64,
         Ordering,
      },
      mpsc,
   },
   thread::{
      self,
      ThreadId,
   },
   time::Duration,
};

use phoenix_hook::image::Image;
use phoenix_runtime::{
   Platform,
   UiRefusal,
};
use phoenix_sigs::locate::gpui::composer_input::{
   ComposerInput,
   Insertion,
};

use crate::{
   Desktop,
   gpui::RawAnyElement,
   located,
};

thread_local! {
   pub(super) static FIELD_DRAWN: Cell<bool> = const { Cell::new(false) };
   static IN_FIELD: Cell<bool> = const { Cell::new(false) };
   #[cfg(any(x86_desktop, target_os = "macos"))]
   pub(super) static LIST_DRAWN: Cell<bool> = const { Cell::new(false) };
}

type RenderFn = unsafe extern "C" fn(usize, usize, usize, usize, usize) -> RawAnyElement;

static INPUT: OnceLock<ComposerInput> = OnceLock::new();
static ORIG_FIELD: OnceLock<RenderFn> = OnceLock::new();
static UI_THREAD: OnceLock<ThreadId> = OnceLock::new();
static PENDING: Mutex<Vec<Edit>> = Mutex::new(Vec::new());
static DRAWN: AtomicU64 = AtomicU64::new(0);

struct Edit {
   channel: u64,
   text:    Arc<String>,
   done:    mpsc::Sender<()>,
}

pub(super) fn install(image: &Image<'static>, ix: &located::LazyIndex<'_>) {
   let input = match located::COMPOSER_INPUT.get(ix) {
      Ok(input) => input,
      Err(err) => {
         log::warn!("composer insertion: {err}");
         return;
      },
   };
   if let Some(field) = input.field {
      let Some(orig) = (unsafe {
         crate::hook::<RenderFn>(
            image,
            field,
            field_detour as *const () as usize,
            "composer insertion: message box hook failed",
         )
      }) else {
         return;
      };
      let _ = ORIG_FIELD.set(orig);
   }
   let _ = INPUT.set(input);
}

pub(super) fn in_field() -> bool {
   IN_FIELD.get()
}

pub(super) fn bar_draws_field() -> bool {
   INPUT.get().is_some_and(|input| input.field.is_none())
}

unsafe extern "C" fn field_detour(
   a0: usize,
   a1: usize,
   a2: usize,
   a3: usize,
   a4: usize,
) -> RawAnyElement {
   let orig = *ORIG_FIELD
      .get()
      .expect("the detour only runs once ORIG_FIELD is set");
   let in_field = IN_FIELD.replace(true);
   let previous_field = FIELD_DRAWN.replace(false);
   #[cfg(any(x86_desktop, target_os = "macos"))]
   let previous_list = LIST_DRAWN.replace(false);
   let out = unsafe { orig(a0, a1, a2, a3, a4) };
   IN_FIELD.set(in_field);
   if FIELD_DRAWN.replace(previous_field) {
      unsafe { apply(a0, a1, a3, a4) };
   }
   #[cfg(any(x86_desktop, target_os = "macos"))]
   LIST_DRAWN.set(previous_list);
   out
}

pub fn insert(desktop: &Desktop, text: &str) -> Result<(), UiRefusal> {
   INPUT.get().ok_or(UiRefusal::NotFoundInThisBuild)?;
   if UI_THREAD
      .get()
      .is_none_or(|id| *id == thread::current().id())
   {
      return Err(UiRefusal::Failed);
   }
   let channel = desktop
      .here()
      .channel
      .and_then(|id| id.parse().ok())
      .ok_or(UiRefusal::Failed)?;
   request(
      channel,
      text,
      Duration::from_secs(1),
      super::buttons::invalidate_composers,
   )
}

pub fn located() -> bool {
   INPUT.get().is_some()
}

pub fn queue(channel: u64, text: &str) {
   let (done, _) = mpsc::channel();
   PENDING
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .push(Edit {
         channel,
         text: Arc::new(text.to_owned()),
         done,
      });
   super::buttons::invalidate_composers();
}

pub fn insert_soon(text: &str) -> bool {
   let Some(channel) = drawn_channel() else {
      return false;
   };
   queue(channel, text);
   true
}

pub fn drawn_channel() -> Option<u64> {
   Some(DRAWN.load(Ordering::Relaxed)).filter(|&channel| channel != 0)
}

fn request(
   channel: u64,
   text: &str,
   timeout: Duration,
   redraw: impl FnOnce(),
) -> Result<(), UiRefusal> {
   let (done, reply) = mpsc::channel();
   let text = Arc::new(text.to_owned());
   PENDING
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .push(Edit {
         channel,
         text: Arc::clone(&text),
         done,
      });
   redraw();
   if reply.recv_timeout(timeout).is_ok() {
      return Ok(());
   }
   let mut pending = PENDING.lock().unwrap_or_else(PoisonError::into_inner);
   if let Some(index) = pending
      .iter()
      .position(|edit| Arc::ptr_eq(&edit.text, &text))
   {
      pending.remove(index);
      return Err(UiRefusal::Failed);
   }
   drop(pending);
   reply.recv().map_err(|_| UiRefusal::Failed)
}

#[repr(C)]
struct BorrowedString {
   capacity: usize,
   bytes:    *const u8,
   len:      usize,
}

type Insert = unsafe extern "C" fn(*const u8, *mut c_void, *const BorrowedString);
type Update =
   unsafe extern "C" fn(*mut c_void, *const u8, *const u8, usize, *mut InsertClosure, *const u8);

#[repr(C)]
struct InsertClosure {
   text:   *mut *const BorrowedString,
   editor: *const u8,
   done:   *mut u8,
}

unsafe fn insert_text(
   insertion: Insertion,
   editor: *const u8,
   app: *mut c_void,
   string: &BorrowedString,
) -> bool {
   match insertion {
      Insertion::Call(insert) => {
         let insert = unsafe { std::mem::transmute::<usize, Insert>(insert) };
         unsafe { insert(editor, app, string) };
         true
      },
      Insertion::Update(held) => {
         let update = unsafe { std::mem::transmute::<usize, Update>(held.update) };
         let mut text = ptr::from_ref(string);
         let mut done = 0_u8;
         let mut closure = InsertClosure {
            text: &raw mut text,
            editor,
            done: &raw mut done,
         };
         unsafe {
            update(
               app,
               editor,
               ptr::with_exposed_provenance(held.name),
               held.name_size,
               &raw mut closure,
               ptr::with_exposed_provenance(held.table),
            );
            (&raw const done).read_volatile() == 1
         }
      },
   }
}

pub(super) unsafe fn apply(pane: usize, channel: usize, window: usize, cx: usize) {
   let Some(input) = INPUT.get() else { return };
   UI_THREAD.get_or_init(|| thread::current().id());
   if channel != 0 {
      DRAWN.store(channel as u64, Ordering::Relaxed);
   }
   let window = ptr::with_exposed_provenance::<*const usize>(window);
   let active = unsafe {
      let cell = window.byte_add(input.active).read();
      cell.add(2).cast::<u8>().read()
   };
   if active != 1 {
      return;
   }
   let pane = ptr::with_exposed_provenance::<u8>(pane);
   #[cfg(any(x86_desktop, target_os = "macos"))]
   crate::ctrl_enter::message_box_drawn(
      unsafe { pane.add(input.editor).cast::<u64>().read_unaligned() },
      LIST_DRAWN.get(),
   );
   let mut pending = PENDING.lock().unwrap_or_else(PoisonError::into_inner);
   if !pending.iter().any(|edit| edit.channel == channel as u64) {
      return;
   }
   let cx = ptr::with_exposed_provenance::<*mut c_void>(cx);
   let edits: Vec<_> = pending
      .extract_if(.., |edit| edit.channel == channel as u64)
      .collect();
   drop(pending);
   let (editor, app) = unsafe { (pane.add(input.editor), cx.read()) };
   for edit in edits {
      let string = BorrowedString {
         capacity: edit.text.capacity(),
         bytes:    edit.text.as_ptr(),
         len:      edit.text.len(),
      };
      if unsafe { insert_text(input.insert, editor, app, &string) } {
         let _ = edit.done.send(());
      } else {
         log::warn!("composer insertion: the message box is gone");
      }
   }
}
