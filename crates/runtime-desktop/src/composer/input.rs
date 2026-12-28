use std::{
   cell::Cell,
   ffi::c_void,
   ptr,
   sync::{
      Mutex,
      OnceLock,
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
   InsertUpdate,
   Insertion,
};

use super::buttons::redraw_composers;
use crate::{
   Desktop,
   detour::{
      Original,
      function_at,
   },
   gpui::RawAnyElement,
   host::Parts,
   located::{
      COMPOSER_INPUT,
      LazyIndex,
   },
   place,
   switches::locked,
};

type RenderFn = unsafe extern "C" fn(usize, usize, usize, usize, usize) -> RawAnyElement;
type InsertFn = unsafe extern "C" fn(*const u8, *mut c_void, *const Parts);
type UpdateFn =
   unsafe extern "C" fn(*mut c_void, *const u8, *const u8, usize, *mut Change, *const u8);

#[repr(C)]
struct Change {
   text:   *mut *const Parts,
   editor: *const u8,
   done:   *mut u8,
}

const PATIENCE: Duration = Duration::from_secs(1);

static INPUT: OnceLock<ComposerInput> = OnceLock::new();
static FIELD: Original<RenderFn> = Original::new();
static DRAWS_ON: OnceLock<ThreadId> = OnceLock::new();

#[derive(Clone, Copy, Default)]
pub(super) struct Drawn {
   pub(super) field: bool,
   pub(super) list:  bool,
}

thread_local! {
   static SEEN: Cell<Drawn> = const { Cell::new(Drawn { field: false, list: false }) };
   static IN_FIELD: Cell<bool> = const { Cell::new(false) };
}

pub(super) fn watch<T>(draw: impl FnOnce() -> T) -> (T, Drawn) {
   let outer = SEEN.take();
   let drawn = draw();
   (drawn, SEEN.replace(outer))
}

pub(super) fn saw(what: impl FnOnce(&mut Drawn)) {
   let mut seen = SEEN.get();
   what(&mut seen);
   SEEN.set(seen);
}

pub(super) fn in_field() -> bool {
   IN_FIELD.get()
}

pub(super) fn bar_draws_field() -> bool {
   INPUT.get().is_some_and(|input| input.field.is_none())
}

pub fn located() -> bool {
   INPUT.get().is_some()
}

pub(super) fn install(image: &Image<'static>, ix: &LazyIndex<'_>) {
   let input = match COMPOSER_INPUT.get(ix) {
      Ok(input) => input,
      Err(err) => return log::warn!("composer insertion: {err}"),
   };
   let what = "composer insertion: message box hook failed";
   let ready = input
      .field
      .is_none_or(|field| unsafe { FIELD.at_entry(image, field, draw_field, what) });
   if ready {
      INPUT.get_or_init(|| input);
   }
}

unsafe extern "C" fn draw_field(
   pane: usize,
   channel: usize,
   c: usize,
   window: usize,
   cx: usize,
) -> RawAnyElement {
   let (field, seen) = watch(|| {
      let outer = IN_FIELD.replace(true);
      let field = unsafe { (FIELD.function())(pane, channel, c, window, cx) };
      IN_FIELD.set(outer);
      field
   });
   if seen.field {
      unsafe { apply(pane, channel, window, cx, seen.list) };
   }
   field
}

struct Edit {
   ticket:  u64,
   channel: u64,
   text:    String,
   done:    mpsc::Sender<()>,
}

struct Edits {
   waiting: Mutex<Vec<Edit>>,
   tickets: AtomicU64,
}

static EDITS: Edits = Edits::new();

impl Edits {
   const fn new() -> Self {
      Self {
         waiting: Mutex::new(Vec::new()),
         tickets: AtomicU64::new(0),
      }
   }

   fn add(&self, channel: u64, text: &str) -> (u64, mpsc::Receiver<()>) {
      let (done, answer) = mpsc::channel();
      let ticket = self.tickets.fetch_add(1, Ordering::Relaxed);
      locked(&self.waiting).push(Edit {
         ticket,
         channel,
         text: text.to_owned(),
         done,
      });
      (ticket, answer)
   }

   fn take(&self, channel: u64) -> Vec<Edit> {
      let of_channel = |edit: &mut Edit| edit.channel == channel;
      locked(&self.waiting).extract_if(.., of_channel).collect()
   }

   fn take_back(&self, ticket: u64) -> bool {
      let mut waiting = locked(&self.waiting);
      let before = waiting.len();
      waiting.retain(|edit| edit.ticket != ticket);
      waiting.len() < before
   }

   fn insert(
      &self,
      channel: u64,
      text: &str,
      patience: Duration,
      redraw: impl FnOnce(),
   ) -> Result<(), UiRefusal> {
      let (ticket, answer) = self.add(channel, text);
      redraw();
      let inserted = match answer.recv_timeout(patience) {
         Ok(()) => true,
         Err(_) => !self.take_back(ticket) && answer.recv().is_ok(),
      };
      inserted.then_some(()).ok_or(UiRefusal::Failed)
   }
}

pub fn insert(desktop: &Desktop, text: &str) -> Result<(), UiRefusal> {
   if !located() {
      return Err(UiRefusal::NotFoundInThisBuild);
   }
   let here = thread::current().id();
   if DRAWS_ON.get().is_none_or(|&drawing| drawing == here) {
      return Err(UiRefusal::Failed);
   }
   let channel = desktop.here().channel.and_then(|id| id.parse().ok());
   EDITS.insert(
      channel.ok_or(UiRefusal::Failed)?,
      text,
      PATIENCE,
      redraw_composers,
   )
}

pub fn queue(channel: u64, text: &str) {
   EDITS.add(channel, text);
   redraw_composers();
}

pub fn insert_soon(text: &str) -> bool {
   let channel = drawn_channel();
   if let Some(channel) = channel {
      queue(channel, text);
   }
   channel.is_some()
}

pub fn drawn_channel() -> Option<u64> {
   let (channel, _) = place::COMPOSER.last()?;
   Some(channel)
}

pub(super) unsafe fn apply(pane: usize, channel: usize, window: usize, cx: usize, list: bool) {
   let Some(input) = INPUT.get() else {
      return;
   };
   DRAWS_ON.get_or_init(|| thread::current().id());
   let channel = channel as u64;
   if channel != 0 {
      place::write_in(channel);
   }
   if !unsafe { window_active(input, window) } {
      return;
   }
   let editor = ptr::with_exposed_provenance::<u8>(pane).wrapping_add(input.editor);
   #[cfg(any(x86_desktop, target_os = "macos"))]
   crate::ctrl_enter::message_box_drawn(unsafe { editor.cast::<u64>().read_unaligned() }, list);
   #[cfg(not(any(x86_desktop, target_os = "macos")))]
   let _ = list;
   for edit in EDITS.take(channel) {
      let app = unsafe { ptr::with_exposed_provenance::<*mut c_void>(cx).read() };
      if unsafe { write_text(input.insert, editor, app, &edit.text) } {
         if edit.done.send(()).is_err() {
            log::debug!("composer insertion: nobody waited for this text");
         }
      } else {
         log::warn!("composer insertion: the message box is gone");
      }
   }
}

unsafe fn window_active(input: &ComposerInput, window: usize) -> bool {
   let window = ptr::with_exposed_provenance::<*const usize>(window);
   unsafe {
      let shared = window.byte_add(input.active).read();
      shared.add(2).cast::<u8>().read() == 1
   }
}

unsafe fn write_text(how: Insertion, editor: *const u8, app: *mut c_void, text: &str) -> bool {
   let text = Parts {
      cap: text.len(),
      ptr: text.as_ptr().expose_provenance(),
      len: text.len(),
   };
   match how {
      Insertion::Call(insert) => {
         unsafe { function_at::<InsertFn>(insert)(editor, app, &raw const text) };
         true
      },
      Insertion::Update(held) => unsafe { update(held, editor, app, &text) },
   }
}

unsafe fn update(held: InsertUpdate, editor: *const u8, app: *mut c_void, text: &Parts) -> bool {
   let mut text = ptr::from_ref(text);
   let mut done = 0_u8;
   let mut change = Change {
      text: &raw mut text,
      editor,
      done: &raw mut done,
   };
   unsafe {
      function_at::<UpdateFn>(held.update)(
         app,
         editor,
         ptr::with_exposed_provenance(held.name),
         held.name_size,
         &raw mut change,
         ptr::with_exposed_provenance(held.table),
      );
      (&raw const done).read_volatile() == 1
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn a_text_waits_for_its_own_channel() {
      let edits = Edits::new();
      edits.add(1, "one");
      edits.add(2, "two");
      edits.add(1, "three");
      let texts = |channel| {
         let taken = edits.take(channel).into_iter().map(|edit| edit.text);
         taken.collect::<Vec<_>>()
      };
      assert_eq!(texts(3), Vec::<String>::new());
      assert_eq!(texts(1), ["one", "three"]);
      assert_eq!(texts(1), Vec::<String>::new());
      assert_eq!(texts(2), ["two"]);
   }

   #[test]
   fn an_answered_text_is_inserted() {
      let edits = Edits::new();
      let result = edits.insert(1, "hi", Duration::from_secs(5), || {
         for edit in edits.take(1) {
            edit.done.send(()).unwrap();
         }
      });
      assert_eq!(result, Ok(()));
   }

   #[test]
   fn a_text_nobody_took_is_taken_back() {
      let edits = Edits::new();
      let result = edits.insert(1, "hi", Duration::from_millis(1), || {});
      assert_eq!(result, Err(UiRefusal::Failed));
      assert!(edits.take(1).is_empty());
   }

   #[test]
   fn a_text_already_taken_is_waited_for() {
      let edits = Edits::new();
      let result = edits.insert(1, "hi", Duration::from_millis(1), || {
         let taken = edits.take(1);
         thread::spawn(move || {
            thread::sleep(Duration::from_millis(30));
            for edit in taken {
               edit.done.send(()).unwrap();
            }
         });
      });
      assert_eq!(result, Ok(()));
      let dropped = edits.insert(1, "hi", Duration::from_millis(1), || drop(edits.take(1)));
      assert_eq!(dropped, Err(UiRefusal::Failed));
   }

   #[test]
   fn what_is_drawn_inside_stays_inside() {
      let ((), outer) = watch(|| {
         saw(|seen| seen.list = true);
         let ((), inner) = watch(|| saw(|seen| seen.field = true));
         assert!(inner.field && !inner.list);
      });
      assert!(outer.list && !outer.field);
   }
}
