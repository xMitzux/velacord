use std::{
   ffi::c_void,
   mem::MaybeUninit,
   ptr,
   slice,
   sync::{
      Mutex,
      OnceLock,
      PoisonError,
   },
};

use phoenix_hook::x86::copy_from_process;
use phoenix_sigs::locate::clipboard::Clipboard;

use crate::{
   detour::function_at,
   located::{
      self,
      LazyMap,
      OrWarn as _,
   },
};

type Item = [usize; 3];
type ReadCall = unsafe extern "C" fn(*mut Item, *mut c_void);
type WriteCall = unsafe extern "C" fn(*mut [usize; 2], *mut c_void, *mut Item);
type NewStringCall = unsafe extern "C" fn(*mut Item, *mut Item);
type DropEntriesCall = unsafe extern "C" fn(*mut Item);

const WORD: usize = size_of::<usize>();
const NONE: usize = usize::MAX;
const VTABLE_ALIGN: usize = 2 * WORD;
const RC_HEADER: usize = 2 * WORD;
const READY: usize = 1;

struct Calls {
   found:        Clipboard,
   read:         ReadCall,
   write:        WriteCall,
   new_string:   NewStringCall,
   drop_entries: DropEntriesCall,
}

static CALLS: OnceLock<Calls> = OnceLock::new();
static WAITING: Mutex<Option<String>> = Mutex::new(None);

pub enum Read {
   Text(String),
   Other,
   Unavailable,
}

impl From<Clipboard> for Calls {
   fn from(found: Clipboard) -> Self {
      Self {
         read: function_at(found.read),
         write: function_at(found.write),
         new_string: function_at(found.new_string),
         drop_entries: function_at(found.drop_entries),
         found,
      }
   }
}

pub fn install(ix: &LazyMap<'_>) {
   let found = located::LINUX_CLIPBOARD.get(ix);
   let found = found.or_warn("clipboard", "using the clipboard tools");
   if found.is_some_and(|found| CALLS.set(found.into()).is_ok()) {
      phoenix_ui_desktop::set_clipboard_writer(write_soon);
   }
}

pub fn available() -> bool {
   CALLS.get().is_some()
}

fn words<const N: usize>(at: usize) -> Option<[usize; N]> {
   let bytes = copy_from_process(at, N * WORD).filter(|bytes| bytes.len() == N * WORD)?;
   let (words, _) = bytes.as_chunks::<WORD>();
   let mut out = [0; N];
   for (word, raw) in out.iter_mut().zip(words) {
      *word = usize::from_ne_bytes(*raw);
   }
   Some(out)
}

fn idle(found: &Clipboard, app: *mut c_void) -> bool {
   let check = || {
      let [platform, vtable] = words(app.addr().checked_add(found.app_platform)?)?;
      if vtable != found.vtable || platform == 0 {
         return None;
      }
      let [align] = words(vtable + VTABLE_ALIGN)?;
      let data = platform
         .checked_add(align.checked_sub(1)? & !(RC_HEADER - 1))?
         .checked_add(RC_HEADER)?;
      let [shared] = words(data.checked_add(found.shared_borrow)?)?;
      let [client] = words(data.checked_add(found.client)?)?;
      let [borrowed] = words(client.checked_add(found.client_borrow)?)?;
      Some(client != 0 && shared < isize::MAX.cast_unsigned() && borrowed == 0)
   };
   !app.is_null() && check().unwrap_or(false)
}

unsafe fn text_behind(item: &Item, stride: usize) -> Option<String> {
   let &[_, entries, len] = item;
   let mut text = String::new();
   for index in 0..len {
      let entry = ptr::with_exposed_provenance::<usize>(entries + index * stride);
      let (room, bytes, size) = unsafe { (entry.read(), entry.add(1).read(), entry.add(2).read()) };
      if room > isize::MAX.cast_unsigned() || size > room {
         return None;
      }
      let bytes = unsafe { slice::from_raw_parts(ptr::with_exposed_provenance::<u8>(bytes), size) };
      text.push_str(std::str::from_utf8(bytes).ok()?);
   }
   (!text.is_empty()).then_some(text)
}

pub unsafe fn read(app: *mut c_void) -> Read {
   let Some(calls) = CALLS.get() else {
      return Read::Unavailable;
   };
   if !idle(&calls.found, app) {
      log::debug!("clipboard: Discord's clipboard is busy");
      return Read::Unavailable;
   }
   let mut item = [NONE, 0, 0];
   unsafe { (calls.read)(&raw mut item, app) };
   let [room, entries, len] = item;
   if room == NONE {
      return Read::Other;
   }
   if len > room || (len != 0 && entries == 0) {
      log::warn!("clipboard: Discord returned an unknown item");
      return Read::Unavailable;
   }
   let stride = calls.found.entry_stride;
   let text = unsafe { text_behind(&item, stride) };
   unsafe {
      (calls.drop_entries)(&raw mut item);
      if room != 0
         && let (_, Some(dealloc)) = crate::discord::allocator_of_discord()
      {
         dealloc(
            ptr::with_exposed_provenance_mut(entries),
            room * stride,
            WORD,
         );
      }
   }
   text.map_or(Read::Other, Read::Text)
}

fn write_soon(text: &str) -> bool {
   if crate::gpui::layout().is_none() {
      return false;
   }
   *WAITING.lock().unwrap_or_else(PoisonError::into_inner) = Some(text.to_owned());
   if crate::redraw::kick() {
      return true;
   }
   take().is_none()
}

fn take() -> Option<String> {
   WAITING
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .take()
}

pub fn waiting() -> bool {
   WAITING
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .is_some()
}

unsafe fn write(text: &str, app: *mut c_void) -> bool {
   let Some(calls) = CALLS.get() else {
      return false;
   };
   if !idle(&calls.found, app) {
      return false;
   }
   let len = text.len();
   let bytes = if len == 0 {
      ptr::dangling_mut::<u8>()
   } else {
      let Some(bytes) = crate::gpui::discords_alloc(len, 1).filter(|bytes| !bytes.is_null()) else {
         return false;
      };
      unsafe { ptr::copy_nonoverlapping(text.as_ptr(), bytes, len) };
      bytes
   };
   let mut string = [len, bytes.expose_provenance(), len];
   let mut item = MaybeUninit::<Item>::uninit();
   let mut task = [0; 2];
   unsafe {
      (calls.new_string)(item.as_mut_ptr(), &raw mut string);
      (calls.write)(&raw mut task, app, item.as_mut_ptr());
   }
   task == [READY, 0]
}

pub unsafe fn flush(app: *mut c_void) {
   let Some(text) = take() else { return };
   if !unsafe { write(&text, app) } {
      log::debug!("clipboard: Discord did not take the text, using the clipboard tools");
      use_tools(text);
   }
}

pub fn stop_trying() {
   if let Some(text) = take() {
      use_tools(text);
   }
}

fn use_tools(text: String) {
   std::thread::spawn(move || {
      if let Err(err) = phoenix_ui_desktop::copy_with_tools(&text) {
         log::warn!("copy: {err}");
      }
   });
}
