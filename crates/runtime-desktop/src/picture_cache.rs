use std::{
   ffi::c_void,
   mem,
   sync::{
      Arc,
      Mutex,
      OnceLock,
      PoisonError,
   },
};

type Forget = unsafe extern "C" fn(*const Text, usize, *mut c_void);

#[repr(C)]
struct Text {
   room: usize,
   text: *const u8,
   len:  usize,
}

static FORGET: OnceLock<Forget> = OnceLock::new();
static OLD: Mutex<Vec<Arc<str>>> = Mutex::new(Vec::new());

pub fn install(ix: &crate::located::LazyIndex<'_>) {
   match crate::located::FORGET_MEDIA.get(ix) {
      Ok(forget) => {
         let _ = FORGET.set(unsafe { mem::transmute::<usize, Forget>(forget) });
      },
      Err(err) => log::warn!("background picture: {err}, replaced pictures stay in memory"),
   }
}

pub fn forget(urls: impl Iterator<Item = Arc<str>>) {
   if FORGET.get().is_none() {
      return;
   }
   let mut old = OLD.lock().unwrap_or_else(PoisonError::into_inner);
   old.extend(urls);
   let nothing = old.is_empty();
   drop(old);
   if !nothing {
      crate::redraw::kick();
   }
}

pub fn waiting() -> bool {
   FORGET.get().is_some() && !OLD.lock().unwrap_or_else(PoisonError::into_inner).is_empty()
}

pub fn free(app: *mut c_void) {
   let Some(forget) = FORGET.get() else { return };
   let old = mem::take(&mut *OLD.lock().unwrap_or_else(PoisonError::into_inner));
   let urls = old
      .iter()
      .map(|url| {
         Text {
            room: url.len(),
            text: url.as_ptr(),
            len:  url.len(),
         }
      })
      .collect::<Vec<_>>();
   unsafe { forget(urls.as_ptr(), urls.len(), app) };
}
